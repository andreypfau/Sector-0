use super::*;
use crate::render::hud_2d::HudVertex;
use crate::tactical::artillery::sample_qa_artillery_preview;
use crate::tactical::uav::sample_qa_uav_preview;
use sector0_data::vehicle::DeployKind;

fn text_vertices(hud: &ExtractedTacticalHud, w: f32, h: f32) -> Vec<HudVertex> {
    let mut batch = HudBatch::new();
    draw_tactical_hud_2d(&mut batch, hud, w, h, None, [0; 3]);
    batch.verts.into_iter().filter(|v| v.mode == 1.).collect()
}

// Match the atlas coordinates from the real font, independent of placement and scale.
fn find_label<'a>(verts: &'a [HudVertex], label: &str) -> Option<&'a HudVertex> {
    let mut sample = HudBatch::new();
    sample.text(0., 0., 1., label, TAC_CREAM);
    verts
        .windows(sample.verts.len())
        .step_by(6)
        .find(|row| row.iter().zip(&sample.verts).all(|(v, s)| v.uv == s.uv))
        .and_then(|row| row.first())
}

fn assert_legible(verts: &[HudVertex], w: f32, h: f32) {
    assert!(!verts.is_empty());
    let mut previous = Vec::new();
    for glyph in verts.chunks_exact(6) {
        let [x, y] = glyph[0].pos_px;
        let [r, b] = glyph[2].pos_px;
        assert!(
            x >= 4. && y >= 4. && r <= w - 4. && b <= h - 4.,
            "{w}x{h}: clipped label at {x},{y}..{r},{b}"
        );
        assert!(
            b - y >= 6.99,
            "{w}x{h}: unreadable glyph at {x},{y}: {}px",
            b - y
        );
        for &(x0, y0, r0, b0) in &previous {
            assert!(
                x >= r0 || y >= b0 || r <= x0 || b <= y0,
                "{w}x{h}: overlapping glyphs at {x},{y} and {x0},{y0}"
            );
        }
        previous.push((x, y, r, b));
    }
}

#[test]
fn cameras_fit_long_coordinates_and_keep_a_full_pixel_per_font_cell() {
    for spec in [
        "mavic_3t",
        "fpv_quad_10",
        "rq20_puma",
        "lancet_3",
        "shahed_136",
    ] {
        let (mut rec, mut tel) = sample_qa_uav_preview(spec, false, 0.6);
        rec.pos = [-29_999_999., -64., -29_999_999.];
        tel.remaining_drops = 0;
        let hud = ExtractedTacticalHud {
            uav_live: Some(rec),
            uav_telemetry: Some(tel),
            uav_zoom: 1.,
            heading: 359.8,
            ..Default::default()
        };
        for (w, h) in [
            (320., 240.),
            (360., 640.),
            (640., 360.),
            (1280., 720.),
            (3440., 1440.),
        ] {
            let verts = text_vertices(&hud, w, h);
            assert_legible(&verts, w, h);
            assert!(find_label(&verts, "78%").is_some());
        }
    }
}

#[test]
fn camera_mode_matches_feed_and_missing_values_are_never_invented() {
    let (rec, _) = sample_qa_uav_preview("rq20_puma", true, 0.);
    let hud = ExtractedTacticalHud {
        uav_live: Some(rec),
        ..Default::default()
    };
    let verts = text_vertices(&hud, 1280., 720.);
    assert!(find_label(&verts, "FLIR").is_some());
    assert!(find_label(&verts, "0.0X").is_none());
    assert!(find_label(&verts, "%").is_none());
}

#[test]
fn zero_quality_hides_the_entire_scene_until_a_current_sample_arrives() {
    for spec in [
        "rq20_puma",
        "mavic_3t",
        "fpv_quad_10",
        "lancet_3",
        "shahed_136",
    ] {
        let (rec, mut tel) = sample_qa_uav_preview(spec, false, 0.);
        tel.link_q = 0.0;
        let mut hud = ExtractedTacticalHud {
            uav_live: Some(rec),
            uav_telemetry: Some(tel),
            ..Default::default()
        };
        for (w, h) in [(320., 240.), (1280., 720.), (2016., 864.)] {
            let txt = text_vertices(&hud, w, h);
            assert_legible(&txt, w, h);
            assert!(find_label(&txt, "НЕТ ВИДЕОСИГНАЛА").is_some(), "{spec}");
            assert!(find_label(&txt, "%").is_none());
            assert!(find_label(&txt, "XYZ").is_none());
            assert!(find_label(&txt, "[I]").is_some());
            let mut batch = HudBatch::new();
            draw_tactical_hud_2d(&mut batch, &hud, w, h, None, [0; 3]);
            assert_eq!(batch.verts[0].pos_px, [0., 0.]);
            assert_eq!(batch.verts[2].pos_px, [w, h]);
            assert_eq!(batch.verts[0].color[3], 1.);
        }
        let tel = hud.uav_telemetry.as_mut().unwrap();
        tel.link_q = 0.05;
        let restored = text_vertices(&hud, 1280., 720.);
        assert!(find_label(&restored, "НЕТ ВИДЕОСИГНАЛА").is_none());
        assert!(find_label(&restored, "5%").is_some());
    }
}

#[test]
fn temporary_loss_masks_the_feed_and_restores_current_status() {
    let (rec, tel) = sample_qa_uav_preview("fpv_quad_10", false, 0.);
    let mut hud = ExtractedTacticalHud {
        uav_live: Some(rec),
        uav_telemetry: Some(tel),
        ..Default::default()
    };
    let clear = text_vertices(&hud, 1280., 720.);
    let normal = find_label(&clear, "100%").unwrap();
    hud.uav_impact_static = true;
    let blank = text_vertices(&hud, 1280., 720.);
    assert!(find_label(&blank, "%").is_none());
    hud.uav_impact_static = false;
    hud.uav_telemetry.as_mut().unwrap().link_q = 0.1;
    let restored = text_vertices(&hud, 1280., 720.);
    let weak = find_label(&restored, "10%").unwrap();
    assert_ne!(normal.color, weak.color);
    assert_eq!(normal.pos_px[1], weak.pos_px[1]);
}

#[test]
fn signal_loss_message_fits_a_small_window() {
    let hud = ExtractedTacticalHud {
        uav_impact_static: true,
        ..Default::default()
    };
    assert_legible(&text_vertices(&hud, 320., 240.), 320., 240.);
}

#[test]
fn single_pixel_button_hints_align_with_the_font_atlas() {
    let mut batch = HudBatch::new();
    draw_tactical_button(
        &mut batch,
        UiRect::new(73.25, 529., 94., 36.),
        "МЕНЮ",
        "ПРОБЕЛ",
        UiBtnStyle::Normal,
        false,
    );
    let verts: Vec<_> = batch.verts.into_iter().filter(|v| v.mode == 1.).collect();
    let hint = find_label(&verts, "ПРОБЕЛ").unwrap();
    let [x, y] = hint.pos_px;
    assert_eq!([x, y], [x.round(), y.round()]);
}

#[test]
fn map_labels_stay_legible_with_long_names_and_no_live_snapshot() {
    let mut hud = ExtractedTacticalHud {
        arty_open: true,
        arty_altitude_m: 180.,
        ..Default::default()
    };
    hud.arty_caps.display_name = "ПОЛЕВАЯ КАРТА ВЫСОТ".into();
    hud.arty_caps.shell_name = "ПОДРОБНОЕ НАЗВАНИЕ".into();
    hud.arty_caps.mrsi_max_rounds = 3;
    for (w, h) in [(320., 240.), (640., 360.), (1280., 720.), (3440., 1440.)] {
        let verts = text_vertices(&hud, w, h);
        assert_legible(&verts, w, h);
        assert!(find_label(&verts, "ГОТОВ").is_none());
    }
}

#[test]
fn map_captions_and_keys_fit_their_rows_with_a_live_snapshot() {
    let mut hud = ExtractedTacticalHud {
        arty_open: true,
        arty_altitude_m: 180.,
        arty_solution: sample_qa_artillery_preview().solution,
        arty_trajectory_view: true,
        ..Default::default()
    };
    hud.arty_caps.ammo_remaining = 1;
    hud.arty_caps.deploy_kind = DeployKind::RearSpade;
    hud.arty_caps.can_fire_undeployed = true;
    hud.arty_caps.mrsi_max_rounds = 3;
    for (mode, layout) in [
        (0, MlrsFireMode::None),
        (2, MlrsFireMode::AreaCreepingSalvo),
        (4, MlrsFireMode::MultiTargetGmlrs),
    ] {
        hud.arty_caps.mlrs_mode = layout;
        hud.arty_fire_mode = mode;
        for (w, h) in [(320., 240.), (640., 360.), (1280., 720.), (3440., 1440.)] {
            assert_legible(&text_vertices(&hud, w, h), w, h);
        }
    }
}
