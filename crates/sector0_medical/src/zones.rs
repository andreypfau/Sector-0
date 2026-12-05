/// Tarkov-inspired 7 localized player body zones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BodyZone {
    Head,
    Thorax,
    Stomach,
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
}

impl BodyZone {
    /// Canonical order matching `PlayerMedicalState::zones`.
    pub const ALL: [Self; 7] = [
        Self::Head,
        Self::Thorax,
        Self::Stomach,
        Self::LeftArm,
        Self::RightArm,
        Self::LeftLeg,
        Self::RightLeg,
    ];

    /// Default Tarkov-inspired max HP for each zone (total = 440.0).
    pub const fn default_max_hp(self) -> f32 {
        match self {
            Self::Head => 35.0,
            Self::Thorax => 85.0,
            Self::Stomach => 70.0,
            Self::LeftArm | Self::RightArm => 60.0,
            Self::LeftLeg | Self::RightLeg => 65.0,
        }
    }

    pub const fn is_vital(self) -> bool {
        matches!(self, Self::Head | Self::Thorax)
    }

    pub const fn is_limb(self) -> bool {
        matches!(
            self,
            Self::LeftArm | Self::RightArm | Self::LeftLeg | Self::RightLeg
        )
    }
}

/// Runtime health and status flags for a single body zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoneHealth {
    pub zone: BodyZone,
    pub hp: f32,
    pub max_hp: f32,
    pub fractured: bool,
    pub bleeding: bool,
}

impl ZoneHealth {
    pub const fn new(zone: BodyZone) -> Self {
        let max_hp = zone.default_max_hp();
        Self {
            zone,
            hp: max_hp,
            max_hp,
            fractured: false,
            bleeding: false,
        }
    }
}

/// High-level player life state.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LifeState {
    Alive,
    Downed { bleedout_s: f32 },
    Dead,
}

/// Ragdoll dismemberment severity emitted upon death.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DismembermentKind {
    IntactRagdoll,
    ZoneDestroyed(BodyZone),
    FullBlastScatter,
}

/// Complete 7-zone medical state for a player.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerMedicalState {
    pub zones: [ZoneHealth; 7],
    pub life_state: LifeState,
    pub movement_speed_mult: f32,
    pub aim_sway_mult: f32,
}

impl PlayerMedicalState {
    pub const fn new() -> Self {
        Self {
            zones: [
                ZoneHealth::new(BodyZone::Head),
                ZoneHealth::new(BodyZone::Thorax),
                ZoneHealth::new(BodyZone::Stomach),
                ZoneHealth::new(BodyZone::LeftArm),
                ZoneHealth::new(BodyZone::RightArm),
                ZoneHealth::new(BodyZone::LeftLeg),
                ZoneHealth::new(BodyZone::RightLeg),
            ],
            life_state: LifeState::Alive,
            movement_speed_mult: 1.0,
            aim_sway_mult: 1.0,
        }
    }

    pub fn zone(&self, zone: BodyZone) -> &ZoneHealth {
        let [
            head,
            thorax,
            stomach,
            left_arm,
            right_arm,
            left_leg,
            right_leg,
        ] = &self.zones;
        match zone {
            BodyZone::Head => head,
            BodyZone::Thorax => thorax,
            BodyZone::Stomach => stomach,
            BodyZone::LeftArm => left_arm,
            BodyZone::RightArm => right_arm,
            BodyZone::LeftLeg => left_leg,
            BodyZone::RightLeg => right_leg,
        }
    }

    pub fn zone_mut(&mut self, zone: BodyZone) -> &mut ZoneHealth {
        let [
            head,
            thorax,
            stomach,
            left_arm,
            right_arm,
            left_leg,
            right_leg,
        ] = &mut self.zones;
        match zone {
            BodyZone::Head => head,
            BodyZone::Thorax => thorax,
            BodyZone::Stomach => stomach,
            BodyZone::LeftArm => left_arm,
            BodyZone::RightArm => right_arm,
            BodyZone::LeftLeg => left_leg,
            BodyZone::RightLeg => right_leg,
        }
    }

    pub fn total_hp(&self) -> f32 {
        self.zones.iter().map(|z| z.hp.max(0.0)).sum()
    }

    /// Recomputes `movement_speed_mult` and `aim_sway_mult` from current zone and life state.
    pub fn recompute_modifiers(&mut self) {
        match self.life_state {
            LifeState::Dead => {
                self.movement_speed_mult = 0.0;
                self.aim_sway_mult = 0.0;
                return;
            }
            LifeState::Downed { .. } => {
                self.movement_speed_mult = 0.15;
                self.aim_sway_mult = 2.5;
                return;
            }
            LifeState::Alive => {}
        }

        let mut speed = 1.0_f32;
        let mut sway = 1.0_f32;
        let mut any_bleeding = false;

        for z in &self.zones {
            let ratio = if z.max_hp > 0.0 {
                (z.hp / z.max_hp).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if z.bleeding {
                any_bleeding = true;
            }
            match z.zone {
                BodyZone::LeftLeg | BodyZone::RightLeg => {
                    if z.hp <= 0.0 || z.fractured {
                        speed *= 0.4;
                    } else if ratio < 1.0 {
                        speed *= 1.0 - 0.15 * (1.0 - ratio);
                    }
                }
                BodyZone::Stomach => {
                    if z.hp <= 0.0 {
                        speed *= 0.85;
                    }
                }
                BodyZone::LeftArm | BodyZone::RightArm => {
                    if z.hp <= 0.0 || z.fractured {
                        sway += 1.25;
                    } else if ratio < 1.0 {
                        sway += 0.4 * (1.0 - ratio);
                    }
                }
                BodyZone::Head | BodyZone::Thorax => {
                    if ratio < 1.0 {
                        sway += 0.5 * (1.0 - ratio);
                    }
                }
            }
        }

        if any_bleeding {
            sway += 0.25;
        }

        self.movement_speed_mult = speed.clamp(0.15, 1.0);
        self.aim_sway_mult = sway.clamp(1.0, 5.0);
    }
}

impl Default for PlayerMedicalState {
    fn default() -> Self {
        Self::new()
    }
}
