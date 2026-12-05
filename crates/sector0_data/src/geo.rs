use std::collections::BTreeMap;

use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::DataError;

/// Parsed Bedrock / GeckoLib `.geo.json` model (coordinates in 16 units = 1 m).
#[derive(Debug, Clone, PartialEq)]
pub struct GeoModel {
    pub format_version: String,
    pub identifier: String,
    pub texture_width: u32,
    pub texture_height: u32,
    pub visible_bounds_width: f32,
    pub visible_bounds_height: f32,
    pub visible_bounds_offset: [f32; 3],
    pub bones: Vec<GeoBone>,
}

/// A skeletal bone inside a [`GeoModel`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoBone {
    pub name: String,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub pivot: [f32; 3],
    #[serde(default)]
    pub rotation: [f32; 3],
    #[serde(default)]
    pub cubes: Vec<GeoCube>,
}

/// A cuboid attached to a [`GeoBone`] in model rest-pose coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoCube {
    pub origin: [f32; 3],
    pub size: [f32; 3],
    #[serde(default)]
    pub pivot: Option<[f32; 3]>,
    #[serde(default)]
    pub rotation: Option<[f32; 3]>,
    #[serde(default)]
    pub inflate: f32,
    #[serde(default)]
    pub mirror: bool,
    #[serde(default)]
    pub uv: Option<GeoUv>,
}

/// Either legacy box UV origin or per-face Bedrock UV definitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GeoUv {
    Box([f32; 2]),
    Faces(BTreeMap<String, GeoFaceUv>),
}

/// Pixel-space UV rectangle on the model texture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoFaceUv {
    pub uv: [f32; 2],
    #[serde(default)]
    pub uv_size: [f32; 2],
}

#[derive(Debug, Deserialize)]
struct RawGeoRoot {
    format_version: String,
    #[serde(rename = "minecraft:geometry")]
    geometry: Vec<RawGeometry>,
}

#[derive(Debug, Deserialize)]
struct RawGeometry {
    description: RawGeoDescription,
    #[serde(default)]
    bones: Vec<GeoBone>,
}

#[derive(Debug, Deserialize)]
struct RawGeoDescription {
    identifier: String,
    texture_width: u32,
    texture_height: u32,
    #[serde(default)]
    visible_bounds_width: f32,
    #[serde(default)]
    visible_bounds_height: f32,
    #[serde(default)]
    visible_bounds_offset: [f32; 3],
}

/// Converts Bedrock `.geo.json` bone rotation `[rx, ry, rz]` (degrees) into a right-handed `Quat`.
///
/// Blockbench mirrors X when compiling Bedrock geometry, so right-handed ZYX rotation in
/// `.geo.json` space maps to `(-rz, +ry, -rx)`.
pub fn bedrock_rotation_to_quat(rot_deg: [f32; 3]) -> Quat {
    Quat::from_euler(
        EulerRot::ZYX,
        (-rot_deg[2]).to_radians(),
        rot_deg[1].to_radians(),
        (-rot_deg[0]).to_radians(),
    )
}

impl GeoBone {
    /// Rest-pose local rotation quaternion of this bone around `self.pivot`.
    pub fn rotation_quat(&self) -> Quat {
        bedrock_rotation_to_quat(self.rotation)
    }
}

impl GeoCube {
    /// Local rotation quaternion of this cube around `self.pivot`, or identity if unrotated.
    pub fn rotation_quat(&self) -> Quat {
        self.rotation
            .map(bedrock_rotation_to_quat)
            .unwrap_or(Quat::IDENTITY)
    }
}

impl GeoModel {
    /// Finds a bone by exact name.
    pub fn find_bone(&self, name: &str) -> Option<&GeoBone> {
        self.bones.iter().find(|b| b.name == name)
    }

    /// Returns the index of a bone by name.
    pub fn bone_index(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name == name)
    }

    /// Total number of cubes across all bones in the model.
    pub fn total_cubes(&self) -> usize {
        self.bones.iter().map(|b| b.cubes.len()).sum()
    }

    /// Computes the rest-pose model-space skinning matrix `T(pivot) * R * T(-pivot)` composed
    /// down the bone parent chain. Returns `None` if the bone is missing or has a cycle.
    pub fn rest_bone_world_transform(&self, bone_name: &str) -> Option<Mat4> {
        let mut chain = Vec::new();
        let mut current = Some(bone_name);
        let max_depth = self.bones.len();

        while let Some(name) = current {
            if chain.len() >= max_depth {
                return None;
            }
            let bone = self.find_bone(name)?;
            chain.push(bone);
            current = bone.parent.as_deref();
        }

        let mut mat = Mat4::IDENTITY;
        for bone in chain.into_iter().rev() {
            let pivot = Vec3::from_array(bone.pivot);
            let local = Mat4::from_translation(pivot)
                * Mat4::from_quat(bone.rotation_quat())
                * Mat4::from_translation(-pivot);
            mat *= local;
        }
        Some(mat)
    }
}

fn ensure_finite3(vals: [f32; 3], label: &str) -> Result<(), DataError> {
    if vals.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(DataError::InvalidValue(format!(
            "non-finite float in {label}"
        )))
    }
}

/// Parses a Bedrock/GeckoLib `.geo.json` string into a [`GeoModel`].
pub fn parse_geo_json(json: &str) -> Result<GeoModel, DataError> {
    let raw: RawGeoRoot = serde_json::from_str(json)?;
    let geom = raw
        .geometry
        .into_iter()
        .next()
        .ok_or(DataError::MissingGeometry)?;

    ensure_finite3(
        geom.description.visible_bounds_offset,
        "visible_bounds_offset",
    )?;
    if !geom.description.visible_bounds_width.is_finite()
        || !geom.description.visible_bounds_height.is_finite()
    {
        return Err(DataError::InvalidValue(
            "non-finite visible_bounds dimensions".into(),
        ));
    }

    for bone in &geom.bones {
        ensure_finite3(bone.pivot, &format!("bone `{}` pivot", bone.name))?;
        ensure_finite3(bone.rotation, &format!("bone `{}` rotation", bone.name))?;
        for cube in &bone.cubes {
            ensure_finite3(cube.origin, &format!("cube in `{}` origin", bone.name))?;
            ensure_finite3(cube.size, &format!("cube in `{}` size", bone.name))?;
            if let Some(p) = cube.pivot {
                ensure_finite3(p, &format!("cube in `{}` pivot", bone.name))?;
            }
            if let Some(r) = cube.rotation {
                ensure_finite3(r, &format!("cube in `{}` rotation", bone.name))?;
            }
            if !cube.inflate.is_finite() {
                return Err(DataError::InvalidValue(format!(
                    "non-finite inflate in `{}`",
                    bone.name
                )));
            }
        }
    }

    Ok(GeoModel {
        format_version: raw.format_version,
        identifier: geom.description.identifier,
        texture_width: geom.description.texture_width,
        texture_height: geom.description.texture_height,
        visible_bounds_width: geom.description.visible_bounds_width,
        visible_bounds_height: geom.description.visible_bounds_height,
        visible_bounds_offset: geom.description.visible_bounds_offset,
        bones: geom.bones,
    })
}
