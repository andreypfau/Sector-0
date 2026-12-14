use super::*;
use mcrs_minecraft_engine_item::Selected;

impl TestServer {
    /// Give a specific hotbar stack instead of using an unselected backpack slot.
    pub fn equip_medical(&mut self, player: Entity, id: &'static str, slot: u8) {
        use sector0_server::medical_items::{
            build_medical_or_provision_stack, default_initial_charges,
        };
        let placed = self
            .dim_world()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<Option<&PlayerGameMode>>,
                      table: Res<ItemTable>,
                      vanilla: Option<Res<VanillaInventoryRequests>>,
                      source: Option<Res<EquipmentRequestSource>>| {
                    let item =
                        build_medical_or_provision_stack(id, default_initial_charges(id), &table)
                            .unwrap();
                    sector0_server::equipment_items::replace_slot_stack(
                        player,
                        u16::from(slot),
                        Some((item, 1)),
                        players.get(player).unwrap(),
                        true,
                        vanilla.is_some(),
                        source.map(|s| s.0),
                        &mut commands,
                    )
                },
            )
            .unwrap();
        assert!(placed);
        self.ticks_all(2);
        self.select_item(player, slot);
    }

    pub fn select_item(&mut self, player: Entity, slot: u8) {
        self.dim_world().entity_mut(player).insert(Selected(slot));
    }

    pub fn hold_signal(&mut self, session: PlayerSession, request_id: u32, action: u8, pulse: u16) {
        self.send_sector0(
            session,
            &ClientMessage::MedicalHold(sector0_protocol::MedicalHoldMsg {
                request_id,
                action,
                pulse,
                target_kind: 0,
                target_id: 0,
                zone: None,
                item_slot: 0,
                item_id: String::new(),
            }),
        );
    }

    pub fn finish_hold(
        &mut self,
        session: PlayerSession,
        request_id: u32,
        sid: u32,
    ) -> Vec<OutboundPlayerPacket> {
        let mut packets = Vec::new();
        for pulse in 1..=80 {
            self.hold_signal(session, request_id, 1, pulse);
            let fresh = self.ticks_all(2);
            let done=decode_for_session(&fresh,session).iter().any(|m| matches!(m,ServerMessage::MedicalSessionAck(a) if a.session_id==sid && a.status==ACK_COMPLETED));
            packets.extend(fresh);
            if done {
                packets.extend(self.ticks_all(2));
                return packets;
            }
        }
        panic!("no completion for session {sid}");
    }
}
