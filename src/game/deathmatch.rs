//! Offline arena simulation. The window supplies input and displays snapshots.

mod ai;
mod arsenal;
mod assault;
mod assault_effects;
mod breakables;
pub(crate) mod ctf_training;
pub(crate) mod dm_training;
mod guidance;
mod navigation;
mod objectives;
mod preview;
mod radio;
mod timestep;
pub(crate) mod translocation;
mod turrets;

use super::{
    ArmorKind, Item, Pose, Powerup, PulseBeam, RocketAnimations, Weapon, WeaponAssets, ballistics,
    cheats::{self, Cheats, Flight},
    decals,
    feedback::{BloodHit, DamageFlash, FlashKind},
    liquid::{Impact, LiquidState},
    ordnance,
    shock::{self, cylinder_hit},
};
use crate::{
    collision::{PLAYER_HEIGHT, PLAYER_RADIUS, Walker},
    map::{Map, Vec3},
    mover::{LiftStop, unit},
    render::Camera,
    sound::{BLAST_SOUND_RADIUS, CONTACT_SOUND_RADIUS, LoopId, SoundEvents, WorldLoop},
};
pub use ai::Difficulty;
use arsenal::{ChargeProfile, ChargeShape, Inventory, Path};
use guidance::Pilot;
use navigation::{JumpControl, JumpProgress, LiftRide, Navigation, Step, WAYPOINT_RADIUS};
pub(crate) use objectives::Marker;
pub use objectives::Mode;
pub use timestep::Timestep;

const RESPAWN_DELAY: f32 = 1.25;
const ENFORCER_OFFHAND_DELAY: f32 = 0.20;
const ENFORCER_TWEEN: f32 = 0.05;
const SPAWN_PROTECTION: f32 = 0.75;
const ENVIRONMENT_CREDIT_WINDOW: f32 = 3.0;

#[derive(Clone, Copy)]
pub struct Rules {
    pub mode: Mode,
    pub bots: usize,
    pub frag_limit: i16,
    pub seconds: u16,
    pub difficulty: Difficulty,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            mode: Mode::Deathmatch,
            bots: 3,
            frag_limit: 10,
            seconds: 300,
            difficulty: Difficulty::default(),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Command {
    pub movement: [f32; 2],
    pub descend: bool,
    pub walk: bool,
    pub dodge: Option<[f32; 2]>,
    pub jump: bool,
    pub normal_jump: bool,
    pub primary: bool,
    pub alternate: bool,
    pub restart: bool,
    pub look: [f32; 2],
    pub slot: Option<u8>,
    pub cycle: i8,
    pub preferred: Option<Weapon>,
    pub release_charge: bool,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct PlayerStats {
    pub kills: u16,
    pub captures: u16,
    pub returns: u16,
    pub points_taken: u16,
}

pub struct Fighter {
    character: Option<usize>,
    spree: u16,
    gibbed: bool,
    decapitated: bool,
    corpse_damage: u16,
    character_name: Option<String>,
    pub team: Option<usize>,
    pub walker: Walker,
    pub yaw: f32,
    pitch: f32,
    pub health: u16,
    armor: [u16; 3],
    power: ActivePowerups,
    inventory: Inventory,
    pub weapon: Weapon,
    translocator: Option<translocation::Module>,
    translocator_ready: f32,
    pub selected_at: f32,
    pickup_time: f32,
    pickup: Option<Item>,
    beam_contact: Option<(usize, u16, f32)>,
    beam_last_hit: f32,
    objective_beam: Option<(crate::assault::Target, f32)>,
    pub last_alt: bool,
    zoom: super::SniperZoom,
    rocket_lock: Option<(usize, u16, f32)>,
    rocket_locked: bool,
    enforcer_windup: Option<f32>,
    enforcer_next_hand: usize,
    enforcer_hands: [(f32, bool); 2],
    dual_alt_started: Option<f32>,
    dual_alt_recovered: Option<f32>,
    enforcer_recover: Option<f32>,
    hammer_charge: Option<f32>,
    pulse: Option<(bool, f32)>,
    pulse_ended: Option<(bool, f32)>,
    pub(crate) minigun_firing: bool,
    minigun_stopped_at: Option<f32>,
    charge: Option<Charge>,
    charge_locked: Option<bool>,
    wait_for_fire_release: bool,
    pub score: i16,
    pub deaths: u16,
    pub(crate) stats: PlayerStats,
    pub fired_at: f32,
    pub(crate) fired_count: u32,
    fired_units: u8,
    enforcer_accuracy: [f32; 2],
    bullet_cadence: ballistics::Cadence,
    pub fell_at: Option<f32>,
    pub(crate) hurt_at: f32,
    pub(crate) shield_at: f32,
    landed_at: f32,
    airborne_since: Option<f32>,
    stride_time: f32,
    gait: Gait,
    previous_body: (Vec3, f32),
    body_yaw: f32,
    turn_velocity: f32,
    animation_tween: Option<(BodyFrame, f32)>,
    previous_stair_offset: f32,
    gait_transition: Option<f32>,
    protected_until: f32,
    ready_at: f32,
    liquid: LiquidState,
    last_hostile_impulse: Option<(usize, f32)>,
    portal: Option<usize>,
    spawn: usize,
    bot: Bot,
}

impl Fighter {
    pub fn has_weapon(&self) -> bool {
        self.inventory.owns(self.weapon)
    }

    fn spawn(map: &Map, spawn: usize, time: f32) -> Self {
        let start = map.starts[spawn];
        let walker = Walker::spawn(&map.collision, start.position);
        Self {
            team: None,
            character: None,
            spree: 0,
            gibbed: false,
            decapitated: false,
            corpse_damage: 0,
            character_name: None,
            previous_body: (walker.position, start.yaw),
            body_yaw: start.yaw,
            turn_velocity: 0.0,
            animation_tween: None,
            previous_stair_offset: 0.0,
            gait_transition: None,
            walker,
            yaw: start.yaw,
            pitch: 0.0,
            health: 100,
            armor: [0; 3],
            power: ActivePowerups::default(),
            inventory: Inventory::new(map),
            weapon: Weapon::Enforcer,
            translocator: None,
            translocator_ready: 0.5,
            selected_at: f32::NEG_INFINITY,
            pickup_time: f32::NEG_INFINITY,
            pickup: None,
            beam_contact: None,
            beam_last_hit: f32::NEG_INFINITY,
            objective_beam: None,
            last_alt: false,
            zoom: super::SniperZoom::default(),
            rocket_lock: None,
            rocket_locked: false,
            enforcer_windup: None,
            enforcer_next_hand: 0,
            enforcer_hands: [(f32::NEG_INFINITY, false); 2],
            dual_alt_started: None,
            dual_alt_recovered: None,
            enforcer_recover: None,
            hammer_charge: None,
            pulse: None,
            pulse_ended: None,
            minigun_firing: false,
            minigun_stopped_at: None,
            charge: None,
            charge_locked: None,
            wait_for_fire_release: false,
            score: 0,
            deaths: 0,
            stats: PlayerStats::default(),
            fired_at: f32::NEG_INFINITY,
            fired_count: 0,
            fired_units: 0,
            enforcer_accuracy: [0.4; 2],
            bullet_cadence: ballistics::Cadence::default(),
            fell_at: None,
            hurt_at: f32::NEG_INFINITY,
            shield_at: f32::NEG_INFINITY,
            landed_at: f32::NEG_INFINITY,
            airborne_since: None,
            stride_time: 0.0,
            gait: Gait::Idle,
            protected_until: time + SPAWN_PROTECTION,
            ready_at: time,
            liquid: LiquidState::default(),
            last_hostile_impulse: None,
            portal: None,
            spawn,
            bot: Bot::default(),
        }
    }

    pub fn camera(&self, map: &Map) -> Camera {
        let mut camera = Camera {
            position: self.walker.position,
            yaw: self.yaw,
            pitch: self.pitch,
        };
        camera.position = self.walker.eye(map.collision.profile, camera.right());
        camera
    }

    pub fn ammo(&self) -> Option<u16> {
        self.weapon
            .uses_ammo()
            .then(|| self.inventory.ammo(self.weapon))
    }

    pub fn zoomed(&self) -> bool {
        self.zoom.level > 0.0
    }

    pub fn field_of_view(&self, base: f32) -> f32 {
        self.zoom.fov(base)
    }

    pub fn charge_status(&self, map: &Map, time: f32) -> Option<(u16, f32)> {
        let charge = self.charge?;
        let elapsed = time - charge.since;
        let cost = arsenal::shot(self.weapon, charge.alternate).ammo;
        let cap = charge
            .profile
            .max_units
            .min(self.inventory.ammo(self.weapon) / cost.max(1));
        let rocket = map
            .arsenal
            .get(&self.weapon)
            .and_then(|art| art.rocket.as_ref());
        let units = charge.profile.units(rocket, elapsed, cap);
        let duration = charge.profile.time_for(rocket, cap);
        Some((
            units,
            if duration > 0.0 {
                (elapsed / duration).clamp(0.0, 1.0)
            } else {
                1.0
            },
        ))
    }

    pub(crate) fn owns_dual_enforcers(&self) -> bool {
        self.inventory.dual_enforcer
    }

    pub(crate) fn dual_enforcers(&self) -> bool {
        self.weapon == Weapon::Enforcer && self.owns_dual_enforcers()
    }

    pub(crate) fn enforcer_hand_shot(&self, hand: usize) -> (f32, bool) {
        self.enforcer_hands[hand]
    }

    pub(crate) fn enforcer_hand_animation<'a>(
        &self,
        art: &'a WeaponAssets,
        hand: usize,
        time: f32,
    ) -> (Pose<'a>, Option<(Pose<'a>, f32)>) {
        let (fired, alternate) = self.enforcer_hands[hand];
        let idle = Pose {
            current: &art.view,
            next: &art.view,
            fraction: 0.0,
        };
        let primary = |at| {
            art.primary_motion
                .sample_toward(at - fired, Some(&art.view))
        };
        let delay = hand as f32 * ENFORCER_OFFHAND_DELAY;
        if let Some(started) = self.dual_alt_started {
            let starts = started + delay;
            let before_windup = time < starts;
            let stops = self
                .dual_alt_recovered
                .filter(|&at| at >= started || before_windup)
                .map(|at| at + delay);
            if let Some(stops) = stops
                && time >= stops
                && fired < stops
            {
                if alternate && (fired >= starts || before_windup) {
                    let source = art
                        .alternate_motion
                        .hold_pose(stops - fired)
                        .unwrap_or(idle);
                    let elapsed = time - stops;
                    let target = art
                        .attack_end
                        .sample_toward(elapsed, Some(&art.view))
                        .unwrap_or(idle);
                    return enforcer_tween(source, target, elapsed);
                }
                return (
                    if alternate {
                        idle
                    } else {
                        primary(time).unwrap_or(idle)
                    },
                    None,
                );
            }
            if time >= starts && fired < starts {
                let source = if alternate {
                    idle
                } else {
                    primary(starts).unwrap_or(idle)
                };
                let elapsed = time - starts;
                let target = art.attack_start.hold_pose(elapsed).unwrap_or(idle);
                return enforcer_tween(source, target, elapsed);
            }
            if alternate {
                return (
                    if fired >= starts || (before_windup && stops.is_some()) {
                        art.alternate_motion.hold_pose(time - fired).unwrap_or(idle)
                    } else {
                        idle
                    },
                    None,
                );
            }
        }
        (
            primary(time)
                .or_else(|| {
                    art.select_motion
                        .sample_toward(time - self.selected_at, Some(&art.view))
                })
                .unwrap_or(idle),
            None,
        )
    }

    fn enforcer_hand_pose<'a>(&self, art: &'a WeaponAssets, hand: usize, time: f32) -> Pose<'a> {
        self.enforcer_hand_animation(art, hand, time).0
    }

    pub(crate) fn weapon_pose<'a>(&self, art: &'a WeaponAssets, time: f32) -> Pose<'a> {
        if self.dual_enforcers() {
            return self.enforcer_hand_pose(art, 0, time);
        }
        self.hammer_charge
            .and_then(|since| art.hammer_pose(time - since))
            .or_else(|| {
                self.enforcer_windup
                    .and_then(|since| art.attack_start.hold_pose(time - since))
            })
            .or_else(|| {
                self.enforcer_recover
                    .and_then(|since| art.attack_end.sample_toward(time - since, Some(&art.view)))
            })
            .or_else(|| {
                self.minigun_stopped_at
                    .and_then(|since| art.attack_end.sample_toward(time - since, Some(&art.view)))
            })
            .or_else(|| {
                self.charge.and_then(|charge| {
                    let age = time - charge.since;
                    if self.weapon == Weapon::Rocket {
                        let rocket = art.rocket.as_ref()?;
                        let (slot, rotating, phase) =
                            charge.rocket_phase(rocket, time, self.inventory.ammo(self.weapon));
                        let clip = if rotating {
                            &rocket.rotations[slot]
                        } else {
                            &rocket.loads[slot]
                        };
                        return clip.hold_pose(phase);
                    }
                    art.charge_pose(age)
                })
            })
            .or_else(|| {
                let (alternate, start) = self.pulse?;
                art.pulse_pose(alternate, time - start)
            })
            .or_else(|| {
                let (alternate, start) = self.pulse_ended?;
                art.pulse_end(alternate)
                    .sample_toward(time - start, Some(&art.view))
            })
            .or_else(|| {
                if self.weapon == Weapon::Rocket {
                    art.rocket_fire_pose(
                        self.fired_units,
                        time - self.fired_at,
                        self.ammo().is_some_and(|ammo| ammo > 0),
                    )
                } else if self.weapon == Weapon::Translocator {
                    let rest = if self.translocator.is_some() {
                        art.loaded
                            .frames
                            .first()
                            .map_or(art.view.as_slice(), Vec::as_slice)
                    } else {
                        &art.view
                    };
                    art.fire_motion(self.weapon, self.last_alt)
                        .sample_toward(time - self.fired_at, Some(rest))
                } else if self.weapon == Weapon::Pulse && self.pulse_ended.is_some() {
                    None
                } else if self.weapon == Weapon::Enforcer && self.last_alt {
                    (self.fired_at.is_finite() && self.enforcer_recover.is_none())
                        .then(|| art.alternate_motion.hold_pose(time - self.fired_at))
                        .flatten()
                } else {
                    art.fire_motion(self.weapon, self.last_alt)
                        .sample(time - self.fired_at)
                }
            })
            .or_else(|| {
                art.select_motion
                    .sample_toward(time - self.selected_at, Some(&art.view))
            })
            .or_else(|| {
                if self.weapon != Weapon::Translocator {
                    return None;
                }
                let elapsed = time - self.fired_at.max(self.selected_at);
                if self.translocator.is_some() {
                    art.load
                        .sample_loop(elapsed)
                        .or_else(|| art.loaded.sample(0.0))
                } else {
                    art.walking.sample_loop(elapsed)
                }
            })
            .or_else(|| {
                (self.weapon == Weapon::Bio && self.gait != Gait::Idle)
                    .then(|| art.walking.sample_loop(self.stride_time))
                    .flatten()
            })
            .unwrap_or(Pose {
                current: &art.view,
                next: &art.view,
                fraction: 0.0,
            })
    }

    pub fn armor(&self) -> u16 {
        self.armor.iter().sum::<u16>().min(150)
    }

    pub fn amp_left(&self, time: f32) -> f32 {
        (self.power.amp_until - time).max(0.0)
    }

    pub fn invis_left(&self, time: f32) -> f32 {
        (self.power.invis_until - time).max(0.0)
    }

    pub fn boot_charges(&self) -> u16 {
        self.power.boot_charges
    }

    fn equip(
        &mut self,
        arsenal: &std::collections::HashMap<Weapon, WeaponAssets>,
        weapon: Weapon,
        time: f32,
        sounds: &mut SoundEvents,
        local: bool,
    ) {
        if self.weapon == weapon || !self.inventory.owns(weapon) {
            return;
        }
        self.stop_minigun(arsenal, time, sounds, local);
        let art = arsenal.get(&weapon);
        self.weapon = weapon;
        self.pulse = None;
        self.pulse_ended = None;
        self.minigun_stopped_at = None;
        self.charge = None;
        self.charge_locked = None;
        self.zoom = super::SniperZoom::default();
        self.rocket_lock = None;
        self.rocket_locked = false;
        self.enforcer_windup = None;
        self.enforcer_next_hand = 0;
        self.enforcer_hands = [(f32::NEG_INFINITY, false); 2];
        self.enforcer_accuracy = [0.4; 2];
        self.dual_alt_started = None;
        self.dual_alt_recovered = None;
        self.enforcer_recover = None;
        self.hammer_charge = None;
        self.fired_at = f32::NEG_INFINITY;
        self.selected_at = time;
        self.ready_at =
            time + art.map_or(0.27, |art| art.select_motion.duration().clamp(0.15, 0.55));
        let sound = art.and_then(|art| art.select_sound.as_ref()).cloned();
        if local {
            sounds.extend(sound);
        } else {
            sounds.extend_at(sound, self.walker.position, 500.0, 0.6);
        }
    }

    fn stop_minigun(
        &mut self,
        arsenal: &std::collections::HashMap<Weapon, WeaponAssets>,
        time: f32,
        sounds: &mut SoundEvents,
        local: bool,
    ) {
        if std::mem::take(&mut self.minigun_firing) {
            self.minigun_stopped_at = Some(time);
            super::emit_minigun_wind_down(
                arsenal,
                (!local).then_some(self.walker.position),
                sounds,
            );
        }
    }

    fn capture_body(&mut self) {
        self.body_yaw = self.yaw;
        self.turn_velocity = 0.0;
        self.animation_tween = None;
        self.snapshot_body();
    }

    fn snapshot_body(&mut self) {
        self.previous_body = (self.walker.position, self.body_yaw);
        self.previous_stair_offset = self.walker.stair_offset();
    }

    fn turn_body(&mut self, local: bool, dt: f32) {
        if local {
            self.body_yaw = self.yaw;
            return;
        }
        let remaining = angle_delta(self.yaw, self.body_yaw);
        let desired = (remaining * 10.0).clamp(-4.8, 4.8);
        self.turn_velocity += (desired - self.turn_velocity) * (1.0 - (-14.0 * dt).exp());
        let step = self.turn_velocity * dt;
        self.body_yaw = if step.signum() == remaining.signum() && step.abs() >= remaining.abs() {
            self.yaw
        } else {
            (self.body_yaw + step).rem_euclid(std::f32::consts::TAU)
        };
    }

    pub(crate) fn body_transform(&self, blend: f32) -> (Vec3, f32) {
        let (position, yaw) = self.previous_body;
        let stairs = self.previous_stair_offset
            + (self.walker.stair_offset() - self.previous_stair_offset) * blend;
        (
            position + (self.walker.position - position) * blend + Vec3(0.0, 0.0, stairs * 0.4),
            yaw + angle_delta(self.body_yaw, yaw) * blend,
        )
    }

    fn update_gait(&mut self, dt: f32) {
        let previous = self.gait;
        let velocity = self.walker.velocity();
        let speed = velocity.0.hypot(velocity.1);
        self.stride_time += dt * (speed / 285.0).clamp(0.0, 2.0);
        if let Some(age) = &mut self.gait_transition {
            *age += dt;
            if *age < 0.1 {
                return;
            }
            self.gait_transition = None;
        }
        let (sin, cos) = self.body_yaw.sin_cos();
        let forward = velocity.dot(Vec3(cos, sin, 0.0));
        let side = velocity.dot(Vec3(-sin, cos, 0.0));
        let strafe = Gait::Strafe(usize::from(side > 0.0));
        self.gait = if speed < if self.gait == Gait::Idle { 47.0 } else { 27.0 } {
            Gait::Idle
        } else if side.abs() > forward.abs() * if self.gait == strafe { 0.92 } else { 1.32 } {
            strafe
        } else if forward
            < if self.gait == Gait::Backpedal {
                -15.0
            } else {
                -35.0
            }
        {
            Gait::Backpedal
        } else if speed < if self.gait == Gait::Run { 145.0 } else { 185.0 } {
            Gait::Walk
        } else {
            Gait::Run
        };
        if self.gait != previous {
            self.gait_transition = Some(0.0);
        }
    }

    pub(crate) fn character<'a>(
        &self,
        map: &'a Map,
    ) -> Option<(
        &'a crate::props::characters::Character,
        &'a crate::props::characters::CharacterModel,
    )> {
        let character = map.characters.roster.get(self.character?)?;
        Some((character, &map.characters.models[character.model]))
    }

    fn actor_audio<'a>(&self, map: &'a Map) -> &'a crate::movement::PlayerAudio {
        self.character(map)
            .map_or(&map.player_audio, |(_, model)| &model.audio)
    }

    fn body_frame(&self, map: &Map, id: usize, time: f32) -> Option<BodyFrame> {
        use BodyClip::*;
        let heavy = self.has_weapon()
            && map
                .arsenal
                .get(&self.weapon)
                .is_some_and(|art| art.held_two_handed);
        let clips = self
            .character(map)
            .map_or(&map.player_clips, |(_, model)| &model.clips);
        let (clip, age) = if let Some(at) = self.fell_at {
            if self.gibbed {
                return None;
            }
            (Death(id % 3), time - at)
        } else if map.collision.regions.at(self.walker.position).water {
            (Swim, time)
        } else if time - self.hurt_at < 0.12 && !clips.hurt.frames.is_empty() {
            (Hurt, time - self.hurt_at)
        } else if !self.walker.grounded {
            (
                Air,
                self.airborne_since.map_or(0.0, |started| time - started),
            )
        } else if time - self.landed_at < 0.13 && !clips.land.frames.is_empty() {
            (Land, time - self.landed_at)
        } else {
            match self.gait {
                Gait::Idle if time - self.fired_at < clips.fire.duration() => {
                    (Fire, time - self.fired_at)
                }
                Gait::Walk | Gait::Run
                    if time - self.fired_at < 0.27 && !clips.fire_run.frames.is_empty() =>
                {
                    (FireRun, self.stride_time)
                }
                gait => (
                    Move(gait),
                    if gait == Gait::Idle {
                        time
                    } else {
                        self.stride_time
                    },
                ),
            }
        };
        Some(BodyFrame {
            clip,
            age: age.max(0.0),
            heavy,
        })
    }

    fn sample_body<'a>(&self, map: &'a Map, frame: BodyFrame) -> Option<Pose<'a>> {
        use BodyClip::*;
        let character = self.character(map);
        let (deaths, idle, clips) = character.map_or(
            (&map.player_deaths, &map.player_idle, &map.player_clips),
            |(_, model)| (&model.deaths, &model.idle, &model.clips),
        );
        let carried = |small, large: &'a super::Motion| {
            if frame.heavy && !large.frames.is_empty() {
                large
            } else {
                small
            }
        };
        let (clip, looping) = match frame.clip {
            Death(index) => {
                let decapitation = character
                    .filter(|(_, model)| self.decapitated && !model.decapitation.frames.is_empty())
                    .map(|(_, model)| &model.decapitation);
                (decapitation.unwrap_or(&deaths[index]), false)
            }
            Swim => (carried(&clips.swim, &clips.heavy.swim), true),
            Hurt => (&clips.hurt, false),
            Air => (carried(&clips.air, &clips.heavy.air), false),
            Land => (carried(&clips.land, &clips.heavy.land), false),
            Fire => (carried(&clips.fire, &clips.heavy.fire), false),
            FireRun => (carried(&clips.fire_run, &clips.heavy.fire_run), true),
            Move(gait) => (
                match gait {
                    Gait::Idle => carried(idle, &clips.heavy.idle),
                    Gait::Strafe(side) => &clips.strafe[side],
                    Gait::Backpedal => &clips.backpedal,
                    Gait::Walk => carried(&clips.walk, &clips.heavy.walk),
                    Gait::Run => carried(&clips.run, &clips.heavy.run),
                },
                true,
            ),
        };
        let sampled = if looping {
            clip.sample_loop(frame.age)
        } else {
            clip.sample(frame.age.min((clip.duration() - 0.001).max(0.0)))
        };
        sampled.or_else(|| idle.sample(0.0))
    }

    fn update_animation(&mut self, map: &Map, id: usize, before: Option<BodyFrame>, time: f32) {
        if let Some(before) = before
            && let Some(after) = self.body_frame(map, id, time)
            && (before.clip != after.clip || before.heavy != after.heavy)
        {
            self.animation_tween = Some((before, time));
        }
    }

    #[cfg(test)]
    pub(crate) fn pose<'a>(&self, map: &'a Map, id: usize, time: f32) -> Option<Pose<'a>> {
        self.sample_body(map, self.body_frame(map, id, time)?)
    }

    pub(crate) fn rendered_pose<'a>(
        &self,
        map: &'a Map,
        id: usize,
        time: f32,
        dt: f32,
    ) -> Option<(Pose<'a>, Option<(Pose<'a>, f32)>)> {
        let pose = self.sample_body(map, self.body_frame(map, id, time)?)?;
        let previous = self.animation_tween.and_then(|(frame, started)| {
            let age = (time - started - dt).max(0.0);
            (age < 0.12).then_some((self.sample_body(map, frame)?, age / 0.12))
        });
        Some((pose, previous))
    }
}

fn enforcer_tween<'a>(
    from: Pose<'a>,
    to: Pose<'a>,
    elapsed: f32,
) -> (Pose<'a>, Option<(Pose<'a>, f32)>) {
    (
        to,
        (elapsed < ENFORCER_TWEEN).then_some((from, elapsed / ENFORCER_TWEEN)),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyClip {
    Move(Gait),
    Swim,
    Hurt,
    Air,
    Land,
    Fire,
    FireRun,
    Death(usize),
}

#[derive(Clone, Copy)]
struct BodyFrame {
    clip: BodyClip,
    age: f32,
    heavy: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gait {
    Idle,
    Walk,
    Run,
    Backpedal,
    Strafe(usize),
}

#[derive(Clone, Copy)]
struct Charge {
    since: f32,
    alternate: bool,
    profile: ChargeProfile,
    rocket_cue: Option<(usize, bool)>,
}

impl Charge {
    fn rocket_phase(
        self,
        art: &super::RocketAnimations,
        time: f32,
        ammo: u16,
    ) -> (usize, bool, f32) {
        let cap = self.profile.max_units.min(ammo).max(1);
        let (count, rotating, position) =
            RocketAnimations::load_phase(Some(art), time - self.since, cap as u8);
        (usize::from(count - u8::from(rotating)), rotating, position)
    }
}

#[derive(Default)]
struct ActivePowerups {
    boot_charges: u16,
    boosted_airborne: bool,
    amp_until: f32,
    invis_until: f32,
}

impl ActivePowerups {
    fn wants(&self, power: Powerup, charge: u16, now: f32) -> bool {
        match power {
            Powerup::Boots => charge > self.boot_charges,
            Powerup::Damage => now + f32::from(charge) * 0.1 > self.amp_until,
            Powerup::Invisibility => now + (f32::from(charge) + 1.0) * 0.5 > self.invis_until,
        }
    }
}

#[derive(Default)]
struct Bot {
    target: Option<usize>,
    react_at: f32,
    combat_move: Vec3,
    aim_bias: Option<[f32; 2]>,
    observation: Option<(Vec3, Vec3, f32)>,
    maneuver: Option<(f32, f32)>,
    hidden_since: Option<f32>,
    weapon_mode: Option<(Weapon, bool, f32)>,
    goal: Option<Step>,
    rethink_at: f32,
    last_seen: Option<(Vec3, f32)>,
    lift: Option<ActiveLift>,
    plan_origin: Option<Vec3>,
    blocked_waypoints: Vec<(Vec3, f32)>,
    last_waypoint: Option<Vec3>,
    wall_detour: Vec<Vec3>,
    portal_clear: Option<Vec3>,
    navigation_objective: Option<Vec3>,
    retreat: Option<Retreat>,
    retreat_retry_at: f32,
    gear_pickup: Option<usize>,
    gear_check_at: f32,
    jump: JumpProgress,
    jump_until: Option<f32>,
    route_jump_again_at: f32,
    evasion: Option<Evasion>,
    evade_again_at: f32,
}

struct Evasion {
    direction: Vec3,
    until: f32,
}

impl Bot {
    fn avoid_waypoint(&mut self, point: Vec3, until: f32) {
        self.blocked_waypoints
            .retain(|&(failed, _)| distance_squared(point, failed) >= WAYPOINT_RADIUS.powi(2));
        if self.blocked_waypoints.len() == 12 {
            self.blocked_waypoints.remove(0);
        }
        self.blocked_waypoints.push((point, until));
    }
}

struct Retreat {
    pickup: usize,
    until: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiftPhase {
    Board,
    Ride,
    Leave,
}

struct ActiveLift {
    ride: LiftRide,
    phase: LiftPhase,
    expires: f32,
}

struct Bolt {
    owner: usize,
    position: Vec3,
    velocity: Vec3,
    expires: f32,
    born: f32,
    payload: ProjectilePayload,
    pilot: Option<Pilot>,
    next_trail: f32,
    gel: Option<GelSurface>,
    gel_trigger: Option<f32>,
    seeking: Option<(usize, u16, Vec3, f32)>,
    flight_audio: Option<u64>,
}

struct GelSurface {
    normal: Vec3,
    landed: f32,
    base: Option<(usize, Vec3)>,
    splashes: u8,
}

impl Bolt {
    fn flight_segment(&self) -> ordnance::FlightSegment {
        ordnance::FlightSegment {
            kind: self.payload.kind,
            start: self.position,
            velocity: self.velocity,
        }
    }

    fn trigger_gel(&mut self, now: f32) {
        let due = now + ordnance::bio_trigger_delay(self.born);
        self.gel_trigger = Some(self.gel_trigger.map_or(due, |previous| previous.min(due)));
    }
}

#[derive(Clone, Copy)]
struct ProjectilePayload {
    kind: super::ordnance::Kind,
    damage: u16,
    blast: f32,
    gravity: f32,
    rebounds: u8,
    scale: f32,
}

struct Detonation {
    position: Vec3,
    owner: usize,
    payload: ProjectilePayload,
    wave_offset: Option<Vec3>,
}

pub struct Trace {
    pub start: Vec3,
    pub explosion: ordnance::Kind,
    pub born: f32,
    pub scale: f32,
    pub expires: f32,
    wave: Option<WarheadWave>,
}

struct WarheadWave {
    owner: usize,
    damage_scale: u16,
    struck: Vec<bool>,
}

impl Trace {
    pub fn draws_wave(&self) -> bool {
        self.wave.is_some()
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum HitKind {
    Impact,
    Shot,
    Headshot,
    Hammer,
    Corroded,
    Drowned,
}

#[derive(Clone, Copy)]
struct Hit {
    point: Option<Vec3>,
    kind: HitKind,
    bypass_armor: bool,
    victim: usize,
    owner: Option<usize>,
    damage: u16,
    impulse: Vec3,
}

pub(crate) struct DroppedWeapon {
    prop: Option<usize>,
    pub position: Vec3,
    velocity: Vec3,
    weapon: Weapon,
    ammo: u16,
    available_at: f32,
    expires: f32,
}

impl DroppedWeapon {
    fn from_fighter(map: &Map, fighter: &Fighter, time: f32) -> Option<Self> {
        let weapon = fighter.weapon;
        if matches!(weapon, Weapon::Hammer | Weapon::Translocator)
            || !fighter.inventory.owns(weapon)
        {
            return None;
        }
        let prop = map
            .props
            .iter()
            .position(|prop| matches!(prop.item, Some(Item::Gun(kind)) if kind == weapon));
        if prop.is_none()
            && map
                .arsenal
                .get(&weapon)
                .and_then(|art| art.dropped_pickup.as_ref())
                .is_none()
        {
            return None;
        }
        let camera = fighter.camera(map);
        let position = fighter.walker.position;
        let zone = map.collision.regions.at(position);
        if zone.pain {
            return None;
        }
        Some(Self {
            prop,
            position,
            velocity: camera.forward() * 135.0 + Vec3(0.0, 0.0, 160.0),
            weapon,
            ammo: fighter.inventory.ammo(weapon),
            available_at: time + 0.18,
            expires: time + 30.0,
        })
    }

    pub(crate) fn template<'a>(&self, map: &'a Map) -> Option<&'a crate::props::Prop> {
        self.prop
            .map(|index| &map.props[index])
            .or_else(|| map.arsenal.get(&self.weapon)?.dropped_pickup.as_ref())
    }

    fn tick(&mut self, map: &Map, dt: f32) {
        if self.velocity.dot(self.velocity) <= 0.01 {
            return;
        }
        let zone = map.collision.regions.at(self.position);
        self.velocity = self.velocity + zone.gravity * dt;
        let delta = self.velocity * dt;
        if let Some((point, normal)) =
            map.collision
                .projectile_surface(self.position, delta, 8.0, 9.0)
        {
            self.position = point + normal * 0.5;
            self.velocity = if normal.2 > 0.65 {
                Vec3::default()
            } else {
                ordnance::ricochet(self.velocity, normal, 0.4)
            };
        } else {
            self.position = self.position + delta;
        }
    }
}

struct ShockTargets<'a> {
    game: &'a mut Match,
    map: &'a Map,
    hits: &'a mut Vec<Hit>,
}

impl shock::Targets for ShockTargets<'_> {
    fn trace(&self, owner: usize, start: Vec3, delta: Vec3) -> Option<(shock::Target, f32)> {
        let contact = shock::nearest(
            nearest_hit(&self.game.fighters, owner, start, delta, [0.0, 0.0])
                .map(|(id, at)| (shock::Target::Pawn(id), at)),
            self.game
                .closest_explosive(self.map, start, delta)
                .map(|(id, at)| (shock::Target::Projectile(id), at)),
        );
        shock::nearest(
            shock::nearest(
                contact,
                self.game
                    .translocator_hit(self.map, owner, start, delta)
                    .map(|(id, at)| (shock::Target::Translocator(id), at)),
            ),
            self.game
                .objective_target(self.map, owner, start, delta)
                .map(|(at, target)| (shock::Target::Objective(target), at)),
        )
    }

    fn hit(
        &mut self,
        target: shock::Target,
        owner: usize,
        damage: u16,
        point: Vec3,
        direction: Vec3,
        sounds: &mut SoundEvents,
    ) -> Option<shock::Blast> {
        match target {
            shock::Target::Pawn(victim) => self.hits.push(Hit {
                point: Some(point),
                kind: HitKind::Impact,
                owner: Some(owner),
                victim,
                damage: damage.saturating_mul(self.game.shock_damage_scale(owner)),
                impulse: direction * (f32::from(damage) * 3.4),
                bypass_armor: false,
            }),
            shock::Target::Projectile(index) => {
                self.game
                    .intercept(self.map, index, owner, self.hits, sounds);
            }
            shock::Target::Translocator(id) => self.game.damage_translocator(
                self.map,
                id,
                owner,
                damage.saturating_mul(self.game.shock_damage_scale(owner)),
                direction * (f32::from(damage) * 3.4),
            ),
            shock::Target::Objective(target) => {
                let scale = self.game.shock_damage_scale(owner);
                self.game.damage_objective(
                    self.map,
                    owner,
                    target,
                    damage.saturating_mul(scale),
                    "jolted",
                );
            }
        }
        None
    }
}

pub(crate) struct RatedRoster {
    pub allies: usize,
    pub teams: [Option<String>; 2],
    pub bots: Vec<Option<String>>,
    pub favorites: Vec<Option<Weapon>>,
}

#[derive(Clone, Copy)]
pub(crate) struct CombatAnnouncement {
    pub text: &'static str,
    pub large: bool,
    expires_at: f32,
}

pub struct Match {
    pub(crate) teleports: crate::teleport::Bursts,
    pub(crate) spawn_effects: crate::teleport::Bursts,
    spawn_sounds: Vec<(usize, Vec3)>,
    cheats: Cheats,
    rated_roster: Option<RatedRoster>,
    bot_characters: Vec<usize>,
    dm_training: Option<dm_training::Session>,
    ctf_training: Option<ctf_training::Session>,
    training_keys: Option<[String; 7]>,
    rules: Rules,
    objectives: objectives::Objectives,
    assault: Option<assault::Round>,
    initial_starts: Vec<bool>,
    preferred_start: usize,
    preview_enabled: bool,
    preview: Option<preview::Preview>,
    scene_offset: f32,
    wait_for_start_jump_release: bool,
    pub time: f32,
    clock_time: f64,
    pub fighters: Vec<Fighter>,
    pub finished: bool,
    result_orbit: [f32; 2],
    pub overtime: bool,
    pub(crate) guidance_lost_until: f32,
    pub hud_scale: f32,
    pub(crate) weapon_bob: f32,
    pub show_decals: bool,
    pub decals: decals::Marks,
    pub ballistics: ballistics::Effects,
    pub shock: shock::Shots,
    pub traces: Vec<Trace>,
    pub rocket_trails: ordnance::RocketTrails,
    pub warhead_smoke: ordnance::WarheadSmoke,
    pub(crate) hammer_effects: Vec<super::Effect>,
    body_gibs: Vec<(usize, dm_training::gibs::Gibs)>,
    gib_seed: u32,
    pub(crate) drops: Vec<DroppedWeapon>,
    pub(crate) damage_flash: DamageFlash,
    pub(crate) blood_hits: Vec<BloodHit>,
    bolts: Vec<Bolt>,
    projectile_sequence: u64,
    initial_props: Vec<bool>,
    pickups: Vec<Option<f32>>,
    kill_z: f32,
    navigation: Navigation,
    recent_spawns: Vec<Option<u64>>,
    spawn_sequence: u64,
    announcement: Option<(&'static str, f32)>,
    combat_announcements: [Option<CombatAnnouncement>; 3],
    radio: radio::Radio,
    first_frag: bool,
    player_frags: (u8, f32),
}

pub struct AssaultStatus<'a> {
    pub half: usize,
    pub attacking: bool,
    pub completed: usize,
    pub total: usize,
    pub objective: Option<&'a str>,
    pub notice: Option<(&'a str, &'a str)>,
    pub tutorial: bool,
    pub first_attack: Option<Option<f32>>,
    pub attack_time: Option<f32>,
}

impl Match {
    pub fn new(map: &Map, start: usize, rules: Rules) -> Self {
        Self::with_rated_roster(map, start, rules, None)
    }

    pub(crate) fn with_rated_roster(
        map: &Map,
        start: usize,
        mut rules: Rules,
        rated_roster: Option<RatedRoster>,
    ) -> Self {
        let dm_training = map
            .dm_training
            .as_ref()
            .filter(|_| rules.mode == Mode::Deathmatch)
            .map(dm_training::Session::new);
        let ctf_training = map
            .ctf_training
            .as_ref()
            .filter(|_| rules.mode == Mode::CaptureTheFlag)
            .map(ctf_training::Session::new);
        if dm_training.is_some() || ctf_training.is_some() {
            rules.seconds = 0;
            rules.frag_limit = 3;
        }
        let mut game = Self {
            cheats: Cheats::default(),
            rules,
            rated_roster,
            bot_characters: Vec::new(),
            dm_training,
            ctf_training,
            training_keys: None,
            objectives: objectives::Objectives::new(map, rules.mode, rules.seconds),
            assault: map
                .assault
                .as_ref()
                .filter(|_| rules.mode == Mode::Assault)
                .map(|data| assault::Round::new(data, 0, None)),
            initial_starts: map.starts.iter().map(|start| start.enabled).collect(),
            preferred_start: start,
            preview_enabled: false,
            preview: None,
            scene_offset: 0.0,
            wait_for_start_jump_release: false,
            time: 0.0,
            clock_time: 0.0,
            fighters: Vec::with_capacity(rules.bots + 1),
            finished: false,
            result_orbit: [0.0; 2],
            overtime: false,
            guidance_lost_until: 0.0,
            hud_scale: 1.0,
            weapon_bob: map.collision.profile.bob,
            show_decals: true,
            decals: decals::Marks::default(),
            ballistics: ballistics::Effects::default(),
            shock: shock::Shots::default(),
            traces: Vec::new(),
            rocket_trails: ordnance::RocketTrails::default(),
            warhead_smoke: ordnance::WarheadSmoke::default(),
            hammer_effects: Vec::new(),
            body_gibs: Vec::new(),
            gib_seed: 0x4769_6273,
            teleports: crate::teleport::Bursts::default(),
            spawn_effects: crate::teleport::Bursts::default(),
            spawn_sounds: Vec::new(),
            drops: Vec::new(),
            damage_flash: DamageFlash::default(),
            blood_hits: Vec::new(),
            bolts: Vec::new(),
            projectile_sequence: 0,
            initial_props: map.props.iter().map(|prop| prop.visible).collect(),
            pickups: vec![None; map.props.len()],
            kill_z: map
                .starts
                .iter()
                .map(|start| start.position.2)
                .fold(f32::INFINITY, f32::min)
                - 4096.0,
            navigation: Navigation::new(map),
            recent_spawns: vec![None; map.starts.len()],
            spawn_sequence: 0,
            announcement: None,
            combat_announcements: [None; 3],
            radio: radio::Radio::default(),
            first_frag: false,
            player_frags: (0, f32::NEG_INFINITY),
        };
        game.spawn_all(map);
        game
    }

    pub(crate) fn with_preview(mut self, map: &Map) -> Self {
        self.preview_enabled =
            !self.training_assault() && !self.training_deathmatch() && !self.training_ctf();
        self.enter_preview(map);
        self
    }

    fn enter_preview(&mut self, map: &Map) {
        if self.preview_enabled {
            if self.rated_roster.is_none() {
                let time = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                static SEQUENCE: std::sync::atomic::AtomicU32 =
                    std::sync::atomic::AtomicU32::new(0);
                let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                self.bot_characters =
                    shuffle_characters(&map.characters, (time as u32).rotate_left(13) ^ sequence);
            }
            self.preview = Some(preview::Preview::new(self.fighters[0].camera(map)));
        }
    }

    pub(crate) fn waiting_to_start(&self) -> bool {
        self.preview.is_some()
    }

    pub(crate) fn scene_time(&self) -> f32 {
        self.preview
            .as_ref()
            .map_or(self.scene_offset + self.time, |preview| preview.elapsed)
    }

    fn spawn_all(&mut self, map: &Map) {
        self.fighters.clear();
        let bots = if self.training_assault() || self.dm_training.is_some() || self.training_ctf() {
            0
        } else {
            self.rules.bots
        };
        for _ in 0..=bots {
            self.add_fighter(map);
        }
    }

    fn add_fighter(&mut self, map: &Map) {
        let id = self.fighters.len();
        let spawn = if id == 0
            && !self.rules.mode.team_based()
            && usable_start(map, self.preferred_start).is_some()
        {
            self.preferred_start
        } else {
            self.choose_spawn(map, id, None)
        };
        let mut fighter = self.spawn_at(map, spawn, id);
        fighter.team = self.team_for(id);
        if let Some(name) = id
            .checked_sub(1)
            .and_then(|bot| self.rated_roster.as_ref()?.bots.get(bot)?.as_deref())
        {
            fighter.character = map
                .characters
                .roster
                .iter()
                .position(|character| character.name.eq_ignore_ascii_case(name));
        }
        if let Some(bot) = id.checked_sub(1)
            && !self.bot_characters.is_empty()
        {
            fighter.character = Some(self.bot_characters[bot % self.bot_characters.len()]);
        }
        if fighter.character.is_none() && !map.characters.models.is_empty() {
            let models = map.characters.models.len();
            let model = id % models;
            let variants: Vec<_> = map
                .characters
                .roster
                .iter()
                .enumerate()
                .filter(|(_, character)| character.model == model)
                .map(|(index, _)| index)
                .collect();
            fighter.character = variants.get((id / models) % variants.len().max(1)).copied();
        }
        fighter.character_name = fighter
            .character
            .map(|index| map.characters.roster[index].name.clone());
        self.configure_dm_training_spawn(id, &mut fighter);
        self.fighters.push(fighter);
    }

    fn configure_dm_training_spawn(&self, id: usize, fighter: &mut Fighter) {
        if let Some(training) = &self.dm_training {
            fighter.inventory = Inventory::empty();
            if training.duel {
                fighter.weapon = if id == 0 {
                    Weapon::Shock
                } else {
                    Weapon::Enforcer
                };
                fighter.inventory.grant_training_weapon(fighter.weapon);
            }
        }
    }

    fn spawn_at(&mut self, map: &Map, start: usize, id: usize) -> Fighter {
        self.recent_spawns[start] = Some(self.spawn_sequence);
        self.spawn_sequence += 1;
        let mut fighter = Fighter::spawn(map, start, self.time);
        if !map.objective_art.teleport_burst.frames.is_empty() {
            let position = fighter.walker.position;
            self.spawn_effects
                .record_one((position, fighter.yaw), self.time);
            self.spawn_sounds.push((id, position));
        }
        if matches!(self.mode(), Mode::CaptureTheFlag | Mode::Domination)
            && map
                .arsenal
                .get(&Weapon::Translocator)
                .is_some_and(|assets| assets.translocator.is_some())
        {
            fighter
                .inventory
                .grant_weapon(&map.arsenal, Weapon::Translocator);
        }
        fighter
    }

    pub fn mode(&self) -> Mode {
        self.rules.mode
    }

    pub(crate) fn turret_models<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<
        Item = (
            Vec3,
            Vec3,
            &'a [crate::map::Face],
            Option<super::Pose<'a>>,
            f32,
        ),
    > + 'a {
        self.assault
            .as_ref()
            .zip(map.assault.as_ref())
            .into_iter()
            .flat_map(move |(round, data)| {
                data.turrets
                    .iter()
                    .zip(&round.defenses.guns)
                    .map(move |(turret, gun)| {
                        let direction = Vec3(gun.yaw.cos(), gun.yaw.sin(), 0.0);
                        let rise = if turret.minigun && gun.deployed(turret, self.time) {
                            40.0
                        } else {
                            0.0
                        };
                        (
                            turret.volume.position,
                            direction,
                            turret.base.as_slice(),
                            gun.pose(turret, self.time),
                            rise,
                        )
                    })
            })
    }

    pub(crate) fn turret_projectiles<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, &'a crate::texture::TextureImage, f32)> + 'a {
        self.assault
            .as_ref()
            .zip(map.assault.as_ref())
            .into_iter()
            .flat_map(move |(round, data)| {
                round.defenses.shots.iter().filter_map(move |shot| {
                    let art = data.turrets[shot.turret].projectile.as_ref()?;
                    let age = self.time - shot.born;
                    let count = art.sprites.len().max(1);
                    let image = art.sprites.get((age * 20.0) as usize % count)?.image(age);
                    Some((shot.position, image, art.scale))
                })
            })
    }

    pub(crate) fn turret_smoke<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, &'a crate::texture::TextureImage, f32)> + 'a {
        self.assault
            .as_ref()
            .zip(map.assault.as_ref())
            .into_iter()
            .flat_map(|(round, data)| round.defenses.smoke(data, self.time))
    }

    pub(crate) fn assault_effects<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = ordnance::Visual<'a>> + 'a {
        self.assault
            .iter()
            .flat_map(move |round| round.environment.visuals(map, self.time))
    }

    pub(crate) fn assault_debris<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, Vec3, f32, &'a [crate::map::Face])> + 'a {
        self.assault
            .as_ref()
            .zip(map.assault.as_ref())
            .into_iter()
            .flat_map(|(round, data)| round.debris.visuals(&data.effects))
            .chain(
                self.dm_training
                    .as_ref()
                    .zip(map.dm_training.as_ref())
                    .into_iter()
                    .flat_map(|(training, data)| training.debris.visuals(&data.debris)),
            )
    }

    pub(crate) fn turret_muzzles<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, Vec3, &'a [crate::map::Face])> + 'a {
        self.assault
            .as_ref()
            .zip(map.assault.as_ref())
            .into_iter()
            .flat_map(move |(round, data)| {
                data.turrets
                    .iter()
                    .zip(&round.defenses.guns)
                    .filter_map(move |(turret, gun)| {
                        let (position, direction, until) = gun.flash?;
                        (self.time < until && !turret.muzzle.is_empty()).then_some((
                            position,
                            direction,
                            turret.muzzle.as_slice(),
                        ))
                    })
            })
    }
    fn team_for(&self, fighter: usize) -> Option<usize> {
        if let Some(training) = &self.ctf_training {
            return Some(usize::from(fighter > training.allies));
        }
        if let Some(training) = self
            .assault
            .as_ref()
            .and_then(|round| round.tutorial.as_ref())
        {
            return Some(usize::from(fighter > training.allies));
        }
        if let Some(roster) = &self.rated_roster
            && self.rules.mode.team_based()
        {
            return Some(usize::from(fighter > roster.allies));
        }
        self.rules.mode.team_based().then_some(fighter % 2)
    }

    pub fn training_assault(&self) -> bool {
        self.assault
            .as_ref()
            .is_some_and(|round| round.tutorial.is_some())
    }

    pub fn training_deathmatch(&self) -> bool {
        self.dm_training.is_some()
    }

    pub fn training_ctf(&self) -> bool {
        self.ctf_training.is_some()
    }

    pub fn tutorial_forces_scoreboard(&self) -> bool {
        self.ctf_training
            .as_ref()
            .and_then(|training| training.current)
            .is_some_and(|index| (7..13).contains(&index))
    }

    pub fn ctf_tutorial_subtitle<'a>(&self, map: &'a Map) -> Option<&'a str> {
        let training = self.ctf_training.as_ref()?;
        let index = if self.player_won_rated_match() {
            26
        } else {
            training.current?
        };
        Some(map.ctf_training.as_ref()?.lines[index].0.as_str())
    }

    pub fn set_training_keys(&mut self, keys: [String; 7]) {
        self.training_keys = Some(keys);
    }

    pub fn dm_tutorial_subtitle(&self, map: &Map) -> Option<String> {
        let session = self.dm_training.as_ref()?;
        let index = if self.finished && self.winner() == Some(0) {
            23
        } else {
            session.current?
        };
        let text = &map.dm_training.as_ref()?.lessons.get(index)?.text;
        let mut message = text.clone();
        if text.contains('{') {
            let defaults = ["W", "S", "A", "D", "Space", "Left Mouse", "Right Mouse"];
            for (index, default) in defaults.iter().enumerate() {
                let key = self
                    .training_keys
                    .as_ref()
                    .map_or(*default, |keys| keys[index].as_str());
                message = message.replace(&format!("{{{index}}}"), key);
            }
        }
        Some(message)
    }

    pub(crate) fn training_barrels<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (&'a crate::props::Prop, Vec3)> + 'a {
        self.dm_training
            .as_ref()
            .filter(|session| session.barrels_revealed)
            .zip(map.dm_training.as_ref())
            .into_iter()
            .flat_map(|(session, data)| {
                data.barrels
                    .iter()
                    .zip(&session.barrels)
                    .filter(|(_, state)| state.health >= 0)
                    .map(|(barrel, state)| {
                        (
                            &map.props[barrel.prop],
                            state.volume.position - barrel.volume.position,
                        )
                    })
            })
    }

    pub(crate) fn training_nali<'a>(&self, map: &'a Map) -> Option<(Vec3, Pose<'a>)> {
        let session = self.dm_training.as_ref()?;
        if session.gibs.is_some() {
            return None;
        }
        let position = session.nali?;
        let data = map.dm_training.as_ref()?;
        let pose = if let Some(fell) = session.nali_died {
            let elapsed = self.time - fell;
            data.nali_death.sample(elapsed)
        } else {
            data.nali_idle.sample(self.time % data.nali_idle.duration())
        }?;
        Some((position, pose))
    }

    pub(crate) fn body_gibs<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, Vec3, f32, &'a [crate::map::Face])> + 'a {
        self.body_gibs
            .iter()
            .filter_map(|(family, chunks)| Some((map.player_gibs[*family].as_ref()?, chunks)))
            .flat_map(|(art, chunks)| {
                chunks
                    .models(art)
                    .map(|(origin, spin, faces)| (origin, spin, 1.0, faces))
            })
    }

    pub(crate) fn body_spurts<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, Vec3, Pose<'a>)> + 'a {
        self.body_gibs
            .iter()
            .filter_map(|(family, chunks)| Some((map.player_gibs[*family].as_ref()?, chunks)))
            .flat_map(move |(art, chunks)| chunks.spurts(art, self.time))
    }

    pub(crate) fn training_gibs<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, Vec3, f32, &'a [crate::map::Face])> + 'a {
        self.dm_training
            .as_ref()
            .and_then(|session| session.gibs.as_ref())
            .zip(map.dm_training.as_ref().and_then(|data| data.gibs.as_ref()))
            .into_iter()
            .flat_map(|(gibs, art)| {
                gibs.models(art)
                    .map(|(position, rotation, faces)| (position, rotation, 1.0, faces))
            })
    }

    pub(crate) fn training_spurts<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, Vec3, Pose<'a>)> + 'a {
        self.dm_training
            .as_ref()
            .and_then(|session| session.gibs.as_ref())
            .zip(map.dm_training.as_ref().and_then(|data| data.gibs.as_ref()))
            .into_iter()
            .flat_map(move |(gibs, art)| gibs.spurts(art, self.time))
    }

    pub fn tutorial_subtitle<'a>(&self, map: &'a Map) -> Option<&'a str> {
        let index = self.assault.as_ref()?.tutorial.as_ref()?.subtitle?;
        Some(
            map.assault
                .as_ref()?
                .tutorial
                .as_ref()?
                .lessons
                .get(index)?
                .subtitle
                .as_str(),
        )
    }
    pub fn team_scores(&self) -> Option<[i16; 2]> {
        self.rules
            .mode
            .team_based()
            .then_some(self.objectives.scores)
    }
    pub fn player_won_assault(&self) -> bool {
        self.finished
            && self.assault.is_some()
            && self.objectives.scores[0] > self.objectives.scores[1]
    }

    pub fn player_won_rated_match(&self) -> bool {
        match self.mode() {
            Mode::Assault => self.player_won_assault(),
            Mode::CaptureTheFlag => {
                self.finished
                    && (self.training_ctf() || self.objectives.player_captured)
                    && self.objectives.scores[0] > self.objectives.scores[1]
                    && self.objectives.scores[0] >= self.rules.frag_limit
            }
            _ => self.finished && self.winner() == Some(0),
        }
    }

    pub fn rated_capture_required(&self) -> bool {
        self.mode() == Mode::CaptureTheFlag
            && !self.training_ctf()
            && self.rated_roster.is_some()
            && !self.objectives.player_captured
    }
    pub fn flag_status(&self) -> Option<[&'static str; 2]> {
        self.objectives.flag_status()
    }

    pub fn flag_icon_states(&self) -> Option<[usize; 2]> {
        self.objectives.flag_icon_states()
    }

    pub(crate) fn flag_models(&self, map: &Map, blend: f32) -> [Option<(Vec3, f32, bool)>; 2] {
        self.objectives.flag_models(&self.fighters, map, blend)
    }

    pub(crate) fn control_owners(&self) -> impl Iterator<Item = Option<usize>> + '_ {
        self.objectives.point_owners()
    }

    pub fn fighter_carries_flag(&self, id: usize) -> bool {
        self.objectives.carries_flag(id)
    }
    pub fn lives_left(&self, fighter: usize) -> Option<u16> {
        (self.rules.mode == Mode::LastManStanding).then(|| {
            (self.rules.frag_limit.max(1) as u16).saturating_sub(self.fighters[fighter].deaths)
        })
    }
    pub(crate) fn objective_markers<'a>(
        &'a self,
        map: &'a Map,
    ) -> impl Iterator<Item = (Vec3, Marker, Option<usize>)> + 'a {
        let forts = map
            .assault
            .as_ref()
            .zip(self.assault.as_ref())
            .into_iter()
            .flat_map(|(data, round)| {
                data.forts
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, fort)| {
                        round.active(index).then_some((
                            fort.volume.position,
                            Marker::ControlPoint,
                            Some(1 - round.attack_team),
                        ))
                    })
            });
        self.objectives.markers(&self.fighters).chain(forts)
    }

    fn restart(&mut self, map: &mut Map) {
        if self.ctf_training.is_some() {
            self.ctf_training = map.ctf_training.as_ref().map(ctf_training::Session::new);
        }
        self.dm_training = map
            .dm_training
            .as_ref()
            .filter(|_| self.rules.mode == Mode::Deathmatch)
            .map(dm_training::Session::new);
        self.assault = map
            .assault
            .as_ref()
            .filter(|_| self.rules.mode == Mode::Assault)
            .map(|data| assault::Round::new(data, 0, None));
        self.reset_round(map);
        self.enter_preview(map);
    }

    fn reset_round(&mut self, map: &mut Map) {
        self.teleports = crate::teleport::Bursts::default();
        self.spawn_effects = crate::teleport::Bursts::default();
        self.spawn_sounds.clear();
        self.cheats.flight = Flight::Walk;
        self.time = 0.0;
        self.clock_time = 0.0;
        self.scene_offset = 0.0;
        self.wait_for_start_jump_release = false;
        self.finished = false;
        self.result_orbit = [0.0; 2];
        self.overtime = false;
        self.guidance_lost_until = 0.0;
        self.traces.clear();
        self.rocket_trails = ordnance::RocketTrails::default();
        self.warhead_smoke = ordnance::WarheadSmoke::default();
        self.hammer_effects.clear();
        self.body_gibs.clear();
        self.drops.clear();
        self.damage_flash = DamageFlash::default();
        self.blood_hits.clear();
        self.decals = decals::Marks::default();
        self.ballistics = ballistics::Effects::default();
        self.shock = shock::Shots::default();
        self.bolts.clear();
        self.pickups.fill(None);
        self.restore_map(map);
        self.objectives = objectives::Objectives::new(map, self.rules.mode, self.rules.seconds);
        self.announcement = None;
        self.combat_announcements = [None; 3];
        self.radio = radio::Radio::default();
        self.first_frag = false;
        self.player_frags = (0, f32::NEG_INFINITY);
        self.recent_spawns.fill(None);
        self.spawn_sequence = 0;
        self.spawn_all(map);
    }

    pub fn restore_map(&self, map: &mut Map) {
        for (start, &enabled) in map.starts.iter_mut().zip(&self.initial_starts) {
            start.enabled = enabled;
        }
        for (prop, &visible) in map.props.iter_mut().zip(&self.initial_props) {
            prop.visible = visible;
        }
        for mover in &mut map.movers {
            mover.reset_motion(&mut map.collision);
        }
    }

    fn choose_spawn(&self, map: &Map, fighter: usize, previous: Option<usize>) -> usize {
        let own = self.team_for(fighter);
        let spawn_team = self.assault.as_ref().zip(own).map_or(own, |(round, team)| {
            Some(usize::from(team == round.attack_team))
        });
        let has_team_start = spawn_team.is_some()
            && map
                .start_teams
                .iter()
                .enumerate()
                .any(|(index, &team)| team == spawn_team && usable_start(map, index).is_some());
        map.starts
            .iter()
            .enumerate()
            .filter_map(|(index, _)| {
                if has_team_start && map.start_teams.get(index).copied().flatten() != spawn_team {
                    return None;
                }
                let start = usable_start(map, index)?;
                let mut nearest = 850.0_f32;
                let mut exposed = 0.0_f32;
                let mut occupied = false;
                for (id, other) in self.fighters.iter().enumerate() {
                    if id == fighter || other.health == 0 {
                        continue;
                    }
                    let offset = start - other.walker.position;
                    occupied |= offset.0.hypot(offset.1) < 2.0 * PLAYER_RADIUS + 8.0
                        && offset.2.abs() < 2.0 * PLAYER_HEIGHT;
                    let distance = offset.dot(offset).sqrt();
                    nearest = nearest.min(distance);
                    let eye = other.camera(map).position;
                    let sightline = start + Vec3(0.0, 0.0, 12.0) - eye;
                    if !allied(own, other.team)
                        && distance < 1050.0
                        && map.collision.ray(eye, sightline).is_none()
                    {
                        exposed = exposed.max(290.0 * (1.0 - distance / 1050.0));
                    }
                }
                let last = self.recent_spawns[index];
                let recency = last.map_or(0.0, |last| {
                    45.0 * (5_u64.saturating_sub(self.spawn_sequence - last)) as f32
                });
                let repeat = if previous == Some(index) { 190.0 } else { 0.0 };
                let score = nearest - exposed - recency - repeat;
                Some((index, !occupied, score, last))
            })
            .max_by(|a, b| {
                a.1.cmp(&b.1)
                    .then_with(|| a.2.total_cmp(&b.2))
                    .then_with(|| b.3.cmp(&a.3))
            })
            .map_or_else(
                || map.clear_player_start(self.preferred_start),
                |(spawn, _, _, _)| spawn,
            )
    }

    pub fn remaining(&self) -> u16 {
        let (limit, time) = self.assault.as_ref().map_or(
            (f64::from(self.rules.seconds), self.clock_time),
            |round| {
                (
                    f64::from(round.limit),
                    f64::from(round.conquered_at().unwrap_or(self.time)),
                )
            },
        );
        (limit - time - 1e-7).ceil().max(0.0) as u16
    }

    pub(crate) fn elapsed(&self) -> f32 {
        if self.assault.is_some() {
            self.time
        } else {
            self.clock_time as f32
        }
    }

    pub fn assault_status<'a>(&self, map: &'a Map) -> Option<AssaultStatus<'a>> {
        let round = self.assault.as_ref()?;
        let data = map.assault.as_ref()?;
        let notice = round
            .notice
            .filter(|&(_, until)| self.time < until)
            .map(|(index, _)| {
                (
                    data.forts[index].name.as_str(),
                    data.forts[index].message.as_str(),
                )
            });
        let objective = round
            .destination(data, self.fighters[0].walker.position)
            .map(|index| data.forts[index].name.as_str())
            .filter(|name| !name.trim().is_empty());
        Some(AssaultStatus {
            half: 1 + round.attack_team,
            attacking: round.attack_team == 0,
            completed: round.completed(),
            total: data.forts.len(),
            objective,
            notice,
            tutorial: round.tutorial.is_some(),
            first_attack: round.first_attack,
            attack_time: round.conquered_at(),
        })
    }

    pub fn limits(&self) -> (i16, u16) {
        (self.rules.frag_limit, self.rules.seconds)
    }

    pub(crate) fn hud_state(&self, map: &Map, scale: f32) -> crate::hud_art::State {
        let player = &self.fighters[0];
        crate::hud_art::State {
            hud_scale: scale,
            team: player.team,
            time: self.time,
            pickup_time: player.pickup_time,
            score: player.score,
            health: player.health,
            armor: player.armor,
            boots: player.boot_charges() > 0 || player.power.boosted_airborne,
            amplified: player.amp_left(self.time) > 0.0,
            rocket_locked: player.rocket_locked,
            crosshair_visible: player.health > 0
                && player.has_weapon()
                && !player.zoomed()
                && !self.finished
                && self.pilot_index().is_none(),
            weapon: player.weapon,
            pending: player.weapon,
            ammo: player.has_weapon().then(|| player.ammo()).flatten(),
            owned: Weapon::ALL.map(|weapon| player.inventory.owns(weapon)),
            fractions: Weapon::ALL.map(|weapon| {
                weapon.uses_ammo().then(|| {
                    f32::from(player.inventory.ammo(weapon))
                        / f32::from(player.inventory.capacity(&map.arsenal, weapon).max(1))
                })
            }),
        }
    }

    pub fn standings(&self) -> Vec<usize> {
        let mut ids: Vec<_> = (0..self.fighters.len()).collect();
        ids.sort_by_key(|&id| {
            (
                std::cmp::Reverse(self.lives_left(id).unwrap_or(0)),
                std::cmp::Reverse(self.fighters[id].score),
                id,
            )
        });
        ids
    }

    pub fn winner(&self) -> Option<usize> {
        let standings = self.standings();
        if let Some([red, blue]) = self.team_scores() {
            let team = match red.cmp(&blue) {
                std::cmp::Ordering::Greater => 0,
                std::cmp::Ordering::Less => 1,
                std::cmp::Ordering::Equal => return None,
            };
            return standings
                .into_iter()
                .find(|&id| self.fighters[id].team == Some(team));
        }
        let first = standings[0];
        if let Some(lives) = self.lives_left(first) {
            return standings
                .get(1)
                .is_none_or(|&id| self.lives_left(id).unwrap() < lives)
                .then_some(first);
        }
        standings
            .get(1)
            .is_none_or(|&second| self.fighters[first].score > self.fighters[second].score)
            .then_some(first)
    }

    pub fn fighter_label(&self, id: usize) -> String {
        if id == 0 {
            return "Player (you)".into();
        }
        self.rated_roster
            .as_ref()
            .and_then(|roster| roster.bots.get(id - 1))
            .and_then(|name| name.clone())
            .or_else(|| self.fighters.get(id)?.character_name.clone())
            .unwrap_or_else(|| format!("BOT {id}"))
    }

    pub fn team_label(&self, team: usize) -> &str {
        self.rated_roster
            .as_ref()
            .and_then(|roster| roster.teams.get(team))
            .and_then(|name| name.as_deref())
            .unwrap_or(if team == 0 { "Red team" } else { "Blue team" })
    }

    #[cfg(test)]
    fn named_rated_teams(&self) -> Option<(&str, &str)> {
        let roster = self.rated_roster.as_ref()?;
        Some((roster.teams[0].as_deref()?, roster.teams[1].as_deref()?))
    }

    pub fn pickup_notice(&self) -> Option<Item> {
        let player = &self.fighters[0];
        (self.time - player.pickup_time < 2.0)
            .then_some(player.pickup)
            .flatten()
    }

    pub fn respawn_left(&self) -> Option<f32> {
        self.fighters[0]
            .fell_at
            .map(|at| (at + RESPAWN_DELAY - self.time).max(0.0))
    }

    pub(crate) fn speech<'a>(
        &'a self,
        map: &'a Map,
    ) -> Option<(
        String,
        &'a str,
        Option<usize>,
        Option<&'a crate::texture::Texture>,
    )> {
        let message = self.radio.caption(self.time)?;
        let fighter = self.fighters.get(message.speaker)?;
        let portrait = fighter
            .character(map)
            .and_then(|(character, _)| character.portrait.as_deref());
        Some((
            self.fighter_label(message.speaker),
            message.text.as_str(),
            fighter.team,
            portrait,
        ))
    }

    pub fn announcement(&self) -> Option<&'static str> {
        self.announcement
            .filter(|&(_, until)| self.time < until)
            .map(|(text, _)| text)
            .or_else(|| (self.overtime && !self.finished).then_some("SUDDEN DEATH"))
    }

    pub(crate) fn speech_age(&self) -> f32 {
        self.radio.age(self.time)
    }

    pub(crate) fn speech_location(&self) -> Option<&str> {
        self.radio.caption(self.time)?.location.as_deref()
    }

    pub(crate) fn recent_frags(&self) -> impl Iterator<Item = &str> + Clone {
        self.radio.recent_frags(self.time)
    }

    pub(crate) fn combat_announcements(
        &self,
    ) -> impl Iterator<Item = (CombatAnnouncement, f32)> + '_ {
        self.combat_announcements
            .iter()
            .flatten()
            .filter_map(|&message| {
                let remaining = message.expires_at - self.time;
                (remaining > 0.0).then_some((message, remaining))
            })
    }

    fn announce(&mut self, map: &Map, index: usize, text: &'static str, sounds: &mut SoundEvents) {
        let lane = match index {
            0 | 8..=12 => Some(2),
            5 => Some(1),
            1 | 2 | 6 | 7 => Some(0),
            _ => None,
        };
        if let Some(lane) = lane {
            self.combat_announcements[lane] = Some(CombatAnnouncement {
                text,
                large: matches!(index, 2 | 6 | 7),
                expires_at: self.time + 2.0,
            });
        } else {
            self.announcement = Some((text, self.time + 2.0));
        }
        if let Some(wave) = &map.match_announcer[index] {
            sounds.announce(wave.clone());
        }
    }

    pub fn bio_charging(&self, owner: usize) -> bool {
        !self.finished
            && self.fighters.get(owner).is_some_and(|fighter| {
                fighter.health > 0 && fighter.weapon == Weapon::Bio && fighter.charge.is_some()
            })
    }

    fn pilot_index(&self) -> Option<usize> {
        if self.finished || self.fighters[0].health == 0 {
            return None;
        }
        self.bolts
            .iter()
            .position(|bolt| bolt.owner == 0 && bolt.pilot.is_some())
    }

    pub fn guidance_left(&self) -> Option<f32> {
        self.pilot_index()
            .map(|index| self.bolts[index].expires - self.time)
    }

    pub(crate) fn weapon_loop<'a>(
        &self,
        map: &'a Map,
    ) -> Option<&'a std::sync::Arc<crate::sound::Wave>> {
        let player = &self.fighters[0];
        if self.finished || player.health == 0 {
            return None;
        }
        if self.pilot_index().is_some() {
            return map.arsenal.get(&Weapon::Redeemer)?.charge_loop.as_ref();
        }
        fighter_loop(player, map)
    }

    pub(crate) fn world_loops<'a>(&'a self, map: &'a Map) -> impl Iterator<Item = WorldLoop<'a>> {
        let weapons = self
            .fighters
            .iter()
            .enumerate()
            .skip(1)
            .filter_map(|(id, fighter)| {
                Some(WorldLoop {
                    id: LoopId::Fighter(id),
                    wave: fighter_loop(fighter, map)?,
                    position: fighter.walker.position,
                    radius: CONTACT_SOUND_RADIUS,
                    gain: 0.9,
                })
            });
        let rockets = self.bolts.iter().filter_map(|bolt| {
            let id = bolt.flight_audio?;
            let (wave, radius, gain) =
                map.ordnance[bolt.payload.kind as usize].ambience.as_ref()?;
            Some(WorldLoop {
                id: LoopId::Rocket(id),
                wave,
                position: bolt.position,
                radius: *radius,
                gain: *gain,
            })
        });
        let minigun = map
            .arsenal
            .get(&Weapon::Minigun)
            .and_then(|art| art.fire.as_ref());
        let turrets = self
            .assault
            .as_ref()
            .zip(map.assault.as_ref())
            .into_iter()
            .flat_map(move |(round, data)| {
                data.turrets
                    .iter()
                    .zip(&round.defenses.guns)
                    .enumerate()
                    .filter_map(move |(index, (turret, gun))| {
                        if !turret.minigun || !gun.deployed(turret, self.time) {
                            return None;
                        }
                        Some(WorldLoop {
                            id: LoopId::Turret(index),
                            wave: minigun?,
                            position: turret.volume.position,
                            radius: 2425.0,
                            gain: 0.9,
                        })
                    })
            });
        weapons
            .chain(rockets)
            .chain(turrets)
            .filter(|_| !self.finished)
    }

    pub(crate) fn pulse_beams<'a>(
        &'a self,
        map: &'a Map,
        rendered_player: Option<&'a Camera>,
    ) -> impl Iterator<Item = PulseBeam> + 'a {
        self.fighters
            .iter()
            .enumerate()
            .filter_map(move |(id, fighter)| {
                let (true, started) = fighter.pulse? else {
                    return None;
                };
                if fighter.health == 0 || self.finished {
                    return None;
                }
                let mut beam = PulseBeam::trace(map, &fighter.camera(map), started);
                beam.local = id == 0;
                let delta = beam.end - beam.start;
                if !beam.blocked
                    && let Some((_, fraction)) =
                        nearest_hit(&self.fighters, id, beam.start, delta, [0.0, 0.0])
                {
                    beam.end = beam.start + delta * fraction;
                    beam.hit_player = true;
                    beam.wall = None;
                }
                if id == 0
                    && !beam.blocked
                    && let Some(camera) = rendered_player
                {
                    let muzzle = PulseBeam::muzzle(camera);
                    if map
                        .collision
                        .ray(camera.position, muzzle - camera.position)
                        .is_none()
                    {
                        beam.start = muzzle;
                    }
                }
                Some(beam)
            })
    }

    pub fn player_view(&self, map: &Map) -> Camera {
        if let Some(preview) = &self.preview {
            return preview.camera;
        }
        if let Some(camera) = self.result_camera(map) {
            return camera;
        }
        if let Some(camera) = self.death_camera(map, 1.0) {
            return camera;
        }
        if let Some(index) = self.pilot_index() {
            let bolt = &self.bolts[index];
            return bolt
                .pilot
                .as_ref()
                .unwrap()
                .view(bolt.position, bolt.velocity);
        }
        self.fighters[0].camera(map)
    }

    pub(crate) fn render_view(&self, map: &Map, blend: f32) -> Camera {
        if self.waiting_to_start()
            || self.finished
            || self.pilot_index().is_some()
            || self.assault_end_camera(map).is_some()
        {
            return self.player_view(map);
        }
        if let Some(camera) = self.death_camera(map, blend) {
            return camera;
        }
        let player = &self.fighters[0];
        let eye = player.walker.steady_eye(map.collision.profile);
        let (previous, _) = player.previous_body;
        let offset = player.previous_stair_offset
            + (player.walker.stair_offset() - player.previous_stair_offset) * blend;
        let delta = (previous - player.walker.position) * (1.0 - blend) + Vec3(0.0, 0.0, offset);
        Camera {
            position: map
                .collision
                .ray_surface(eye, delta)
                .map_or(eye + delta, |(point, normal)| point + normal * 0.5),
            yaw: player.yaw,
            pitch: player.pitch,
        }
    }

    fn death_camera(&self, map: &Map, blend: f32) -> Option<Camera> {
        let player = &self.fighters[0];
        let (position, yaw) = player.body_transform(blend);
        Some(Camera::following_death(
            map,
            position,
            yaw,
            self.time - player.fell_at?,
        ))
    }

    pub(crate) fn result_camera(&self, map: &Map) -> Option<Camera> {
        if let Some(camera) = self.assault_end_camera(map) {
            return Some(Camera {
                position: camera.position,
                yaw: camera.rotation.1,
                pitch: camera.rotation.0,
            });
        }
        if !self.finished {
            return None;
        }
        let winner = &self.fighters[self.winner().unwrap_or(0)];
        let subject = winner.walker.position + Vec3(0.0, 0.0, 14.0);
        let radius = 158.0_f32.hypot(58.0);
        let elevation = 58.0_f32.atan2(158.0);
        let position_at = |yaw: f32, pitch: f32| {
            let (sin, cos) = yaw.sin_cos();
            let (up, horizontal) = pitch.sin_cos();
            let direction = Vec3(-cos * horizontal, -sin * horizontal, up);
            let delta = direction * radius;
            let distance = map
                .collision
                .ray_surface(subject, delta)
                .map_or(radius, |(hit, _)| {
                    ((hit - subject).dot(direction) - 12.0).max(0.0)
                });
            (subject + direction * distance, distance)
        };
        let start_yaw = [0.0, 1.0, -1.0, 2.0]
            .map(|quarter| winner.yaw + quarter * std::f32::consts::FRAC_PI_2)
            .into_iter()
            .find(|&yaw| position_at(yaw, elevation).1 >= 72.0)
            .unwrap_or(winner.yaw);
        let yaw = start_yaw + self.result_orbit[0];
        let pitch = elevation + self.result_orbit[1];
        Some(Camera {
            position: position_at(yaw, pitch).0,
            yaw,
            pitch: -pitch,
        })
    }

    pub(crate) fn assault_end_camera<'a>(
        &self,
        map: &'a Map,
    ) -> Option<&'a crate::assault::EndCamera> {
        if self.finished && self.result_orbit != [0.0; 2] {
            return None;
        }
        self.assault.as_ref()?.conquered_at()?;
        map.assault.as_ref()?.end_camera.as_ref()
    }

    pub(crate) fn guided_roll(&self) -> f32 {
        self.pilot_index()
            .and_then(|index| self.bolts[index].pilot.as_ref())
            .map_or(0.0, Pilot::roll)
    }

    pub(crate) fn warhead_shake(&self, eye: Vec3) -> (f32, f32) {
        ordnance::nuclear_shake(
            eye,
            self.time,
            self.traces
                .iter()
                .filter(|trace| trace.draws_wave())
                .map(|trace| (trace.start, trace.born)),
        )
    }

    pub(crate) fn view_shake(&self, eye: Vec3) -> (f32, f32) {
        let (nuclear_roll, nuclear_height) = self.warhead_shake(eye);
        let (roll, height) = self
            .assault
            .as_ref()
            .map_or((0.0, 0.0), |round| round.environment.shake());
        (roll + nuclear_roll, height + nuclear_height)
    }

    pub(crate) fn bolts(
        &self,
    ) -> impl Iterator<
        Item = (
            super::ordnance::Kind,
            Vec3,
            Vec3,
            f32,
            f32,
            Option<f32>,
            bool,
        ),
    > + '_ {
        let camera = self.pilot_index();
        self.bolts
            .iter()
            .enumerate()
            .filter(move |&(index, _)| Some(index) != camera)
            .map(|(_, bolt)| {
                (
                    bolt.payload.kind,
                    bolt.position,
                    bolt.gel
                        .as_ref()
                        .map_or_else(|| unit(bolt.velocity), |surface| surface.normal),
                    self.time - bolt.born,
                    bolt.payload.scale,
                    bolt.gel.as_ref().map(|surface| self.time - surface.landed),
                    bolt.owner == 0,
                )
            })
    }

    pub(crate) fn cheat_command(
        &mut self,
        map: &Map,
        command: &str,
    ) -> (&'static str, SoundEvents) {
        use cheats::Action;
        let mut sounds = SoundEvents::default();
        let player = &mut self.fighters[0];
        let message = match self
            .cheats
            .command(command, map.collision.player_fits(player.walker.position))
        {
            Action::Message(message) => message,
            _ if self.finished || player.health == 0 => "No active player",
            Action::AllAmmo => {
                player.inventory.cheat_refill();
                "Ammo refilled"
            }
            Action::Loaded => {
                for weapon in cheats::LOADED {
                    if !player.inventory.owns(weapon) {
                        player.inventory.grant_weapon(&map.arsenal, weapon);
                    }
                }
                for weapon in Weapon::ALL {
                    if weapon.uses_ammo() && player.inventory.owns(weapon) {
                        player.inventory.grant_ammo(&map.arsenal, weapon, u16::MAX);
                    }
                }
                ArmorKind::Chest.pickup(&mut player.armor);
                ArmorKind::Thigh.pickup(&mut player.armor);
                "Weapons, ammo and armor granted"
            }
            Action::Suicide => {
                self.apply_hit(
                    map,
                    Hit {
                        point: None,
                        kind: HitKind::Impact,
                        victim: 0,
                        owner: Some(0),
                        damage: u16::MAX,
                        bypass_armor: true,
                        impulse: Vec3::default(),
                    },
                    &mut sounds,
                );
                "Suicide"
            }
        };
        (message, sounds)
    }

    #[cfg(test)]
    pub fn step(&mut self, map: &mut Map, command: Command, dt: f32) -> SoundEvents {
        self.step_timed(map, command, dt, f64::from(dt))
    }

    fn step_timed(
        &mut self,
        map: &mut Map,
        mut command: Command,
        dt: f32,
        clock_dt: f64,
    ) -> SoundEvents {
        let mut sounds = SoundEvents::default();
        if let Some(preview) = &mut self.preview {
            if preview.step(map, command, dt) {
                let elapsed = preview.elapsed;
                self.preview = None;
                self.reset_round(map);
                self.scene_offset = elapsed;
                self.wait_for_start_jump_release = command.jump;
                self.fighters[0].wait_for_fire_release = command.primary || command.alternate;
            }
            return sounds;
        }
        if self.wait_for_start_jump_release {
            self.wait_for_start_jump_release = command.jump;
            command.jump = false;
        }
        if self.finished {
            if command.restart {
                self.restart(map);
            } else {
                self.result_orbit[0] =
                    (self.result_orbit[0] + command.look[0]) % std::f32::consts::TAU;
                self.result_orbit[1] = (self.result_orbit[1] - command.look[1]).clamp(-0.95, 1.02);
            }
            return sounds;
        }
        for (id, position) in self.spawn_sounds.drain(..) {
            let sound = map.objective_art.teleport_sound.iter().cloned();
            if id == 0 {
                sounds.extend(sound);
            } else {
                sounds.extend_at(sound, position, CONTACT_SOUND_RADIUS, 1.0);
            }
        }
        let before = self.remaining();
        self.time += dt;
        self.clock_time += clock_dt;
        self.damage_flash.advance(dt);
        self.blood_hits
            .retain(|hit| self.time - hit.born < map.blood.duration());
        let remaining = self.remaining();
        if remaining < before && !self.overtime {
            if let Some((index, _)) = crate::props::COUNTDOWN_SECONDS
                .iter()
                .enumerate()
                .find(|&(_, &second)| second <= before.saturating_sub(1) && second >= remaining)
                && let Some(wave) = &map.countdown_announcer[index]
            {
                sounds.announce(wave.clone());
            }
        }
        if let Some(round) = &mut self.assault
            && let Some(training) = map.assault.as_ref().and_then(|data| data.tutorial.as_ref())
            && round.briefing_step(training, self.time, &mut sounds)
        {
            for _ in 0..training.bots {
                self.add_fighter(map);
            }
        }
        let previous_animation: Vec<_> = self
            .fighters
            .iter_mut()
            .enumerate()
            .map(|(id, fighter)| {
                fighter.snapshot_body();
                fighter
                    .body_frame(map, id, self.time - dt)
                    .map(|frame| (fighter.deaths, frame))
            })
            .collect();
        self.traces.retain(|trace| trace.expires > self.time);
        self.hammer_effects
            .retain(|effect| effect.expires > self.time);
        let flight = self.pilot_index();
        let manual_detonation = flight.and_then(|index| {
            let bolt = &mut self.bolts[index];
            let pilot = bolt.pilot.as_mut().unwrap();
            let explode = pilot.update(
                command.look,
                command.primary || command.alternate,
                dt,
                self.time - bolt.born,
            );
            if explode {
                let bolt = self.bolts.swap_remove(index);
                return Some(Detonation {
                    position: bolt.position,
                    owner: bolt.owner,
                    payload: bolt.payload,
                    wave_offset: Some(Vec3(0.0, 0.0, 16.0)),
                });
            }
            bolt.velocity = pilot.steer(bolt.velocity, dt);
            None
        });
        let mut inputs = Vec::with_capacity(self.fighters.len());
        inputs.push(if flight.is_some() {
            Command::default()
        } else {
            command
        });
        for id in 1..self.fighters.len() {
            inputs.push(self.bot_command(map, id, dt));
        }
        {
            let mut requests = vec![None::<(bool, LiftStop)>; map.movers.len()];
            for fighter in self.fighters.iter().filter(|fighter| fighter.health > 0) {
                if let Some(lift) = &fighter.bot.lift {
                    let riding = lift.phase != LiftPhase::Board;
                    let stop = if riding {
                        lift.ride.from.opposite()
                    } else {
                        lift.ride.from
                    };
                    let request = &mut requests[lift.ride.mover];
                    if request.is_none_or(|(previous_riding, _)| riding && !previous_riding) {
                        *request = Some((riding, stop));
                    }
                }
            }
            let mut walkers: Vec<_> = self
                .fighters
                .iter_mut()
                .filter(|fighter| fighter.health > 0)
                .map(|fighter| &mut fighter.walker)
                .collect();
            let mut cargo = self
                .dm_training
                .as_mut()
                .zip(map.dm_training.as_ref())
                .map(|(session, data)| session.platform_cargo(data))
                .unwrap_or_default();
            for (mover, request) in map.movers.iter_mut().zip(requests) {
                let stop = request.map(|(_, stop)| stop);
                if let Some(round) = &mut self.assault {
                    if let Some((event, attacker)) =
                        mover.tick_scripted(&mut map.collision, &mut walkers, dt, stop)
                    {
                        round.emit(self.time, event, attacker);
                    }
                } else if cargo.is_empty() {
                    mover.tick_many(&mut map.collision, &mut walkers, dt, stop);
                } else {
                    mover.tick_with_cargo(&mut map.collision, &mut walkers, &mut cargo, dt, stop);
                }
            }
        }
        let mut hits = Vec::new();
        for (id, input) in inputs.iter().enumerate() {
            if let Some(fell) = self.fighters[id].fell_at {
                if self.lives_left(id) == Some(0) {
                    continue;
                }
                let extra = if id == 0 {
                    0.0
                } else {
                    let [bias, _] = ai::shot_bias(id, u32::from(self.fighters[id].deaths));
                    (bias + 1.0) * 0.22
                };
                if self.time - fell >= RESPAWN_DELAY + extra {
                    let old = self.fighters[id].spawn;
                    let spawn = self.choose_spawn(map, id, Some(old));
                    let mut respawned = self.spawn_at(map, spawn, id);
                    respawned.character = self.fighters[id].character;
                    respawned.character_name = self.fighters[id].character_name.take();
                    respawned.score = self.fighters[id].score;
                    respawned.deaths = self.fighters[id].deaths;
                    respawned.stats = self.fighters[id].stats;
                    respawned.team = self.team_for(id);
                    self.configure_dm_training_spawn(id, &mut respawned);
                    if id == 0
                        && self
                            .dm_training
                            .as_ref()
                            .is_some_and(|session| !session.duel)
                    {
                        respawned.inventory =
                            std::mem::replace(&mut self.fighters[id].inventory, Inventory::empty());
                        respawned.weapon = self.fighters[id].weapon;
                    }
                    self.fighters[id] = respawned;
                    if id == 0 {
                        self.cheats.flight = Flight::Walk;
                    }
                }
                continue;
            }
            let fighter = &mut self.fighters[id];
            let actor_audio = fighter.actor_audio(map);
            if fighter.weapon == Weapon::Rocket
                && fighter.fired_units > 0
                && fighter.inventory.ammo(Weapon::Rocket) > 0
                && let Some(art) = map.arsenal.get(&Weapon::Rocket)
            {
                let reload_at = fighter.fired_at
                    + RocketAnimations::firing_duration(art.rocket.as_ref(), fighter.fired_units);
                if self.time - dt < reload_at && self.time >= reload_at {
                    if id == 0 {
                        sounds.extend(art.load_sound.iter().cloned());
                    } else {
                        sounds.extend_at(
                            art.load_sound.iter().cloned(),
                            fighter.walker.position,
                            CONTACT_SOUND_RADIUS,
                            0.75,
                        );
                    }
                }
            }
            fighter.yaw = (fighter.yaw + input.look[0]).rem_euclid(std::f32::consts::TAU);
            fighter.pitch = (fighter.pitch + input.look[1]).clamp(-1.48, 1.48);
            fighter.turn_body(id == 0, dt);
            let aim = fighter.camera(map);
            let [forward, strafe] = input.movement;
            if id == 0 && self.cheats.flight != Flight::Walk {
                self.cheats.flight.advance(
                    &mut fighter.walker,
                    &map.collision,
                    &aim,
                    [
                        forward,
                        strafe,
                        f32::from(input.jump) - f32::from(input.descend),
                    ],
                    dt,
                );
                fighter.airborne_since = None;
                continue;
            }
            let walk = aim.forward() * forward + aim.right() * strafe;
            let profile = map.collision.profile;
            let speed = profile.ground_speed * if input.walk { 0.3 } else { 1.0 };
            let speed = speed / walk.dot(walk).sqrt().max(1.0);
            let dodged = !input.walk
                && !map.collision.regions.at(fighter.walker.position).water
                && input.dodge.is_some_and(|[forward, strafe]| {
                    let direction = aim.forward() * forward + aim.right() * strafe;
                    direction.dot(direction) > 0.01
                        && fighter.walker.dodge(profile, unit(direction))
                });
            let swim = aim.look_direction() * forward
                + aim.right() * strafe
                + Vec3(0.0, 0.0, f32::from(input.jump));
            let base_jump = map.collision.profile.jump_speed;
            let use_boots = !input.walk && !input.normal_jump && fighter.power.boot_charges > 0;
            let jump_speed = if use_boots {
                base_jump * 3.0
            } else {
                base_jump
            };
            fighter.walker.air_control_override = (!input.normal_jump
                && (use_boots || fighter.power.boosted_airborne))
                .then_some(1.0);
            let motion = fighter.walker.advance_with_swim(
                &map.collision,
                walk * speed,
                swim,
                input.jump.then_some(jump_speed),
                dt,
            );
            fighter.update_gait(dt);
            let swimming = map.collision.regions.at(fighter.walker.position).water;
            if fighter.walker.grounded || swimming {
                fighter.airborne_since = None;
            } else {
                fighter.airborne_since.get_or_insert(self.time);
            }
            if motion.jump || dodged {
                let boost = use_boots && motion.jump;
                if boost {
                    fighter.power.boot_charges -= 1;
                    fighter.power.boosted_airborne = true;
                }
                let sound = if boost {
                    map.powerups
                        .boots_jump
                        .as_ref()
                        .or(actor_audio.jump.as_ref().or(map.player_audio.jump.as_ref()))
                } else {
                    actor_audio.jump.as_ref().or(map.player_audio.jump.as_ref())
                };
                sounds.extend_at(sound.cloned(), fighter.walker.position, 580.0, 0.8);
            }
            if let Some(speed) = motion.landing.filter(|&speed| !swimming && speed > 105.0) {
                fighter.landed_at = self.time;
                let fall = super::landing_damage(
                    speed,
                    if fighter.power.boosted_airborne {
                        base_jump * 3.0
                    } else {
                        base_jump
                    },
                );
                if fall > 0 {
                    hits.push(Hit {
                        point: None,
                        kind: HitKind::Impact,
                        bypass_armor: false,
                        victim: id,
                        owner: None,
                        damage: fall,
                        impulse: Vec3::default(),
                    });
                }
                let wet = map
                    .collision
                    .regions
                    .at(fighter.walker.position - Vec3(0.0, 0.0, PLAYER_HEIGHT))
                    .water;
                for (wave, gain) in actor_audio.landing(&map.player_audio, speed, base_jump, wet) {
                    sounds.extend_at(Some(wave), fighter.walker.position, 1000.0, gain);
                }
            }
            if motion.landing.is_some() || swimming {
                fighter.power.boosted_airborne = false;
            }
            if let Some(step) = motion.footstep {
                let sound = if swimming {
                    actor_audio
                        .water_step
                        .as_ref()
                        .or(map.player_audio.water_step.as_ref())
                } else {
                    actor_audio.steps[step]
                        .as_ref()
                        .or(map.player_audio.steps[step].as_ref())
                };
                sounds.extend_at(sound.cloned(), fighter.walker.position, 500.0, 0.7);
            }
            let departure = (fighter.walker.position, fighter.yaw);
            if let Some(arrival) = crate::teleport::touched(
                &map.teleporters,
                fighter.walker.position,
                &mut fighter.portal,
            ) && arrival.apply(
                map,
                &mut fighter.walker,
                &mut fighter.yaw,
                id == 0,
                &mut sounds,
            ) {
                self.teleports
                    .record(departure, (fighter.walker.position, fighter.yaw), self.time);
                fighter.capture_body();
                fighter.airborne_since = None;
                fighter.power.boosted_airborne = false;
                fighter.bot.goal = None;
                fighter.bot.portal_clear = None;
                fighter.bot.wall_detour.clear();
                fighter.bot.lift = None;
                fighter.bot.jump_until = None;
                fighter.bot.rethink_at = self.time;
            }
            if fighter.walker.position.2 < self.kill_z {
                hits.push(Hit {
                    point: None,
                    kind: HitKind::Impact,
                    bypass_armor: false,
                    victim: id,
                    owner: None,
                    damage: u16::MAX,
                    impulse: Vec3::default(),
                });
                continue;
            }
            let center = fighter.walker.position;
            let eye = fighter.camera(map).position;
            match fighter
                .liquid
                .step(map, center, eye, self.time, id == 0, &mut sounds)
            {
                Some(impact @ (Impact::Splash(_) | Impact::Drown(_))) => {
                    let (damage, bypass_armor, kind) = match impact {
                        Impact::Splash(damage) => (damage, false, HitKind::Corroded),
                        Impact::Drown(damage) => (damage, true, HitKind::Drowned),
                        Impact::Heal(_) => unreachable!(),
                    };
                    hits.push(Hit {
                        point: None,
                        kind,
                        victim: id,
                        owner: None,
                        damage,
                        bypass_armor,
                        impulse: Vec3::default(),
                    });
                }
                Some(Impact::Heal(amount)) if fighter.health < 100 => {
                    fighter.health = fighter.health.saturating_add(amount).min(100);
                }
                _ => {}
            }
        }
        if let Some(training) = &mut self.dm_training {
            training.move_barrels(map, &mut self.fighters, self.time, dt, &mut sounds);
        }
        self.separate_fighters(map);
        self.collect(map, &mut sounds);
        self.update_drops(map, dt, &mut sounds);
        for (family, chunks) in &mut self.body_gibs {
            if let Some(art) = map.player_gibs[*family].as_ref() {
                chunks.tick(art, map, self.time, dt, &mut self.gib_seed, &mut sounds);
            }
        }
        self.body_gibs.retain(|(_, chunks)| !chunks.expired());
        self.move_translocators(map, dt, &mut sounds);
        self.update_rocket_locks(map, &mut sounds);
        if let Some(detonation) = manual_detonation {
            self.detonate(map, vec![detonation], &mut hits, &mut sounds);
        }
        self.move_bolts(map, dt, &mut hits, &mut sounds);
        let mut shock = std::mem::take(&mut self.shock);
        let now = self.time;
        let blasts = shock.advance(
            map,
            dt,
            now,
            &mut ShockTargets {
                game: self,
                map,
                hits: &mut hits,
            },
            &mut sounds,
        );
        self.shock = shock;
        for (owner, blast) in blasts {
            self.shock_blast(map, owner, blast, &mut hits);
        }
        for (id, input) in inputs.into_iter().enumerate() {
            if !hits
                .iter()
                .any(|hit| hit.victim == id && hit.damage == u16::MAX)
            {
                self.fire_step(map, id, input, dt, &mut hits, &mut sounds);
            }
        }
        self.update_beam_damage(map, dt, &mut hits);
        self.advance_warhead_waves(map, dt, &mut hits, &mut sounds);
        for hit in hits {
            self.apply_hit(map, hit, &mut sounds);
        }
        for (id, (fighter, before)) in self.fighters.iter_mut().zip(previous_animation).enumerate()
        {
            if let Some((deaths, frame)) = before
                && (deaths == fighter.deaths || fighter.fell_at.is_some())
                && (!matches!(frame.clip, BodyClip::Death(_)) || fighter.fell_at.is_some())
            {
                fighter.update_animation(map, id, Some(frame), self.time);
            }
        }
        if let Some(event) = self.dm_training.as_mut().and_then(|training| {
            training.step(map, &self.fighters[0], command, self.time, dt, &mut sounds)
        }) {
            match event {
                dm_training::Event::OpenLocker => {
                    for mover in &mut map.movers {
                        mover.trigger(true);
                    }
                }
                dm_training::Event::Give(weapon) => {
                    self.fighters[0].inventory.grant_training_weapon(weapon)
                }
                dm_training::Event::ResetScore => self.fighters[0].score = 0,
                dm_training::Event::StartDuel => self.add_fighter(map),
            }
        }
        self.objectives.fall_dropped_flags(map, dt, self.kill_z);
        for notice in self.objectives.tick(map, &mut self.fighters, self.time) {
            self.announcement = Some((notice.message(), self.time + 2.0));
            let wave = notice
                .sound()
                .and_then(|index| map.ctf_announcer[index].clone());
            match notice {
                objectives::FlagNotice::Taken(id) => self.say(map, id, radio::Call::Team(2, 10.0)),
                objectives::FlagNotice::Returned(id) => {
                    self.say(map, id, radio::Call::Team(8, 20.0));
                    sounds.extend(wave);
                }
                objectives::FlagNotice::Captured(_, id) => self.report_capture(id, wave),
                objectives::FlagNotice::PointTaken(_, _, id) => {
                    self.say(map, id, radio::Call::Team(11, 15.0))
                }
            }
            if let objectives::FlagNotice::PointTaken(_, index, _) = notice {
                sounds.extend_at(
                    map.objective_art.control_sound.iter().cloned(),
                    map.control_points[index].position,
                    CONTACT_SOUND_RADIUS,
                    1.0,
                );
            }
        }
        if let Some(data) = &map.ctf_training
            && let Some(training) = &mut self.ctf_training
            && let Some(event) = training.step(
                data,
                self.time,
                self.objectives.carries_flag(0),
                self.objectives.scores[0] > 0,
                &mut sounds,
            )
        {
            match event {
                ctf_training::Event::ShowBases => {
                    for mover in &mut map.movers {
                        mover.trigger(true);
                    }
                    let player = &mut self.fighters[0];
                    player.walker = Walker::spawn(&map.collision, Vec3(138.0, 1327.0, -84.0));
                    let units = std::f32::consts::TAU / 65_536.0;
                    player.yaw = 42_295.0 * units;
                    player.pitch = f32::from(62_611_u16 as i16) * units;
                    player.portal = None;
                    player.airborne_since = None;
                    player.capture_body();
                    sounds.extend(data.teleport.iter().cloned());
                }
                ctf_training::Event::StartMatch => {
                    self.objectives.scores = [0; 2];
                    for _ in 0..data.bots {
                        self.add_fighter(map);
                    }
                }
            }
        }
        self.decals.update(self.time);
        self.decals.follow_movers(&map.movers);
        self.ballistics
            .update(map, None, self.time, dt, &mut sounds);
        self.tick_defenses(map, dt, &mut sounds);
        let debris_view = (self.assault.is_some() || self.dm_training.is_some())
            .then(|| self.render_view(map, 1.0));
        if let (Some(session), Some(data), Some(view)) =
            (&mut self.dm_training, &map.dm_training, &debris_view)
        {
            session
                .debris
                .tick(map, &data.debris, view, self.time, dt, &mut sounds);
        }
        if let Some(round) = &mut self.assault {
            round.tick(map, &self.fighters, self.time, &mut sounds);
            if let Some(data) = &map.assault {
                let impulse =
                    round
                        .environment
                        .tick_quakes(&data.effects, &self.fighters[0], self.time, dt);
                self.fighters[0].walker.add_velocity(impulse);
            }
            let (hazard_hits, wall_events) = round.environment.tick(
                map,
                &self.fighters,
                self.time,
                dt,
                &mut self.ballistics,
                &mut self.decals,
                &mut sounds,
                &mut round.debris,
            );
            for event in wall_events {
                round.emit(self.time, event, false);
            }
            if let (Some(data), Some(view)) = (&map.assault, &debris_view) {
                round
                    .debris
                    .tick(map, &data.effects, view, self.time, dt, &mut sounds);
            }
            for hit in hazard_hits {
                self.apply_hit(map, hit, &mut sounds);
            }
        }
        if let Some(round) = &mut self.assault {
            let conquered = round.conquered_at();
            let map_assault = map
                .assault
                .as_ref()
                .expect("Assault round requires map objectives");
            let camera_delay = map_assault.result_delay();
            if let Some(result_at) = conquered
                .map(|at| at + camera_delay)
                .or_else(|| (self.time >= round.limit).then_some(round.limit))
                && self.time >= result_at
            {
                // A rated match ends if the player's opening attack runs out of time.
                let opening_loss = self.rated_roster.is_some()
                    && round.first_attack.is_none()
                    && conquered.is_none();
                if round.tutorial.is_some() || opening_loss {
                    self.finished = true;
                    if conquered.is_some() {
                        self.objectives.scores[0] = 1;
                        if let Some(audio) = map
                            .assault
                            .as_ref()
                            .and_then(|data| data.tutorial.as_ref())
                            .and_then(|training| training.completion.clone())
                        {
                            sounds.push(audio);
                        }
                    } else {
                        self.objectives.scores[1] = 1;
                        self.announce(map, 4, "MATCH LOST", &mut sounds);
                    }
                } else if let Some(first) = round.first_attack {
                    let winner = if conquered.is_some() {
                        Some(round.attack_team)
                    } else {
                        first.map(|_| 1 - round.attack_team)
                    };
                    self.finished = true;
                    if let Some(team) = winner {
                        self.objectives.scores[team] = 1;
                        let (sound, text) = if team == 0 {
                            (3, "MATCH WON")
                        } else {
                            (4, "MATCH LOST")
                        };
                        self.announce(map, sound, text, &mut sounds);
                    }
                } else {
                    self.assault = Some(assault::Round::new(map_assault, 1, Some(conquered)));
                    self.reset_round(map);
                    self.announcement = Some(("SWITCHING SIDES", 3.0));
                }
            }
            return sounds;
        }
        if self
            .dm_training
            .as_ref()
            .is_some_and(|session| !session.duel)
            || self
                .ctf_training
                .as_ref()
                .is_some_and(|session| !session.practice)
        {
            return sounds;
        }
        let score_reached = match self.rules.mode {
            Mode::LastManStanding => {
                self.fighters.len() > 1
                    && self
                        .fighters
                        .iter()
                        .enumerate()
                        .filter(|(id, _)| self.lives_left(*id).unwrap() > 0)
                        .count()
                        <= 1
            }
            Mode::Deathmatch => {
                self.rules.frag_limit > 0
                    && self
                        .fighters
                        .iter()
                        .any(|fighter| fighter.score >= self.rules.frag_limit)
            }
            _ => {
                self.rules.frag_limit > 0
                    && self
                        .objectives
                        .scores
                        .into_iter()
                        .any(|score| score >= self.rules.frag_limit)
            }
        };
        let limit_reached =
            self.overtime || (self.rules.seconds > 0 && self.remaining() == 0) || score_reached;
        if limit_reached {
            if let Some(leader) = self.winner() {
                self.finished = true;
                let (index, text) =
                    if leader == 0 || allied(self.fighters[0].team, self.fighters[leader].team) {
                        (3, "MATCH WON")
                    } else {
                        (4, "MATCH LOST")
                    };
                self.announce(map, index, text, &mut sounds);
                if self.training_ctf()
                    && self.player_won_rated_match()
                    && let Some(data) = &map.ctf_training
                {
                    sounds.tutorial(data.lines[26].1.clone());
                }
                if leader == 0
                    && self.training_deathmatch()
                    && let Some(lesson) = map
                        .dm_training
                        .as_ref()
                        .and_then(|data| data.lessons.get(23))
                {
                    sounds.push(lesson.audio.clone());
                }
            } else if self.rules.mode == Mode::LastManStanding && score_reached {
                self.finished = true;
                self.announcement = Some(("MATCH DRAWN", self.time + 3.0));
            } else {
                self.overtime = true;
            }
        }
        if flight.is_some() && self.pilot_index().is_none() {
            self.fighters[0].wait_for_fire_release = command.primary || command.alternate;
            self.guidance_lost_until = self.time + 0.3;
        }
        self.radio_awareness(map);
        self.radio.update(self.time, &mut sounds);
        sounds
    }

    fn separate_fighters(&mut self, map: &Map) {
        for first in usize::from(self.cheats.flight == Flight::Ghost)..self.fighters.len() {
            let (before, after) = self.fighters.split_at_mut(first + 1);
            let a = &mut before[first];
            if a.health == 0 {
                continue;
            }
            for b in after.iter_mut().filter(|fighter| fighter.health > 0) {
                let delta = b.walker.position - a.walker.position;
                let distance = delta.0.hypot(delta.1);
                let overlap = 2.0 * PLAYER_RADIUS - distance;
                if overlap <= 0.0 || delta.2.abs() >= 2.0 * PLAYER_HEIGHT {
                    continue;
                }
                let direction = if distance > 0.001 {
                    Vec3(delta.0 / distance, delta.1 / distance, 0.0)
                } else {
                    Vec3(1.0, 0.0, 0.0)
                };
                a.walker.carry(&map.collision, direction * (-0.5 * overlap));
                b.walker.carry(&map.collision, direction * (0.5 * overlap));
            }
        }
    }

    fn collect(&mut self, map: &mut Map, sounds: &mut SoundEvents) {
        let mut nearby = Vec::with_capacity(self.fighters.len());
        for (index, prop) in map.props.iter_mut().enumerate() {
            if self.pickups[index].is_some_and(|due| self.time >= due) {
                self.pickups[index] = None;
                prop.visible = true;
            }
            let Some(item) = prop.item.filter(|_| prop.visible) else {
                continue;
            };
            pickup_order(
                &mut nearby,
                &self.fighters,
                prop.position,
                prop.pickup_radius,
                prop.pickup_height,
            );
            for &(_, id) in &nearby {
                let fighter = &mut self.fighters[id];
                if map
                    .collision
                    .ray(prop.position, fighter.walker.position - prop.position)
                    .is_some()
                {
                    continue;
                }
                let new_weapon = match item {
                    Item::Gun(weapon) if !fighter.inventory.owns(weapon) => Some(weapon),
                    _ => None,
                };
                if !take_item(&map.arsenal, fighter, item, self.time) {
                    continue;
                }
                prop.visible = false;
                fighter.pickup_time = self.time;
                fighter.pickup = Some(item);
                self.pickups[index] = Some(self.time + prop.respawn_time.unwrap_or(25.0));
                sounds.extend_at(
                    prop.pickup_sound.iter().cloned(),
                    prop.position,
                    CONTACT_SOUND_RADIUS,
                    1.0,
                );
                if matches!(item, Item::Power(Powerup::Boots, _)) {
                    sounds.extend_at(
                        map.powerups.boots_on.iter().cloned(),
                        prop.position,
                        CONTACT_SOUND_RADIUS,
                        1.0,
                    );
                }
                equip_pickup(
                    &map.arsenal,
                    fighter,
                    new_weapon,
                    self.time,
                    sounds,
                    id == 0,
                );
                break;
            }
        }
    }

    fn update_drops(&mut self, map: &Map, dt: f32, sounds: &mut SoundEvents) {
        let mut nearby = Vec::new();
        self.drops.retain_mut(|drop| {
            drop.tick(map, dt);
            if drop.expires <= self.time
                || drop.position.2 < self.kill_z
                || map.collision.regions.at(drop.position).pain
            {
                return false;
            }
            if self.time < drop.available_at {
                return true;
            }
            let Some(prop) = drop.template(map) else {
                return false;
            };
            pickup_order(
                &mut nearby,
                &self.fighters,
                drop.position,
                prop.pickup_radius,
                prop.pickup_height,
            );
            for &(_, id) in &nearby {
                let fighter = &mut self.fighters[id];
                if map
                    .collision
                    .ray(drop.position, fighter.walker.position - drop.position)
                    .is_some()
                {
                    continue;
                }
                let new_weapon = (!fighter.inventory.owns(drop.weapon)).then_some(drop.weapon);
                if !fighter
                    .inventory
                    .pickup_with_ammo(&map.arsenal, drop.weapon, drop.ammo)
                {
                    continue;
                }
                fighter.pickup_time = self.time;
                fighter.pickup = Some(Item::Gun(drop.weapon));
                sounds.extend_at(
                    prop.pickup_sound.iter().cloned(),
                    drop.position,
                    CONTACT_SOUND_RADIUS,
                    1.0,
                );
                equip_pickup(
                    &map.arsenal,
                    fighter,
                    new_weapon,
                    self.time,
                    sounds,
                    id == 0,
                );
                return false;
            }
            true
        });
    }

    fn update_rocket_locks(&mut self, map: &Map, sounds: &mut SoundEvents) {
        for id in 0..self.fighters.len() {
            let fighter = &self.fighters[id];
            if fighter.weapon != Weapon::Rocket || fighter.health == 0 {
                continue;
            }
            let eye = fighter.camera(map);
            let candidate = self
                .fighters
                .iter()
                .enumerate()
                .filter(|&(target, other)| {
                    target != id
                        && other.health > 0
                        && !allied(fighter.team, other.team)
                        && (other.invis_left(self.time) <= 0.0 || self.time - other.fired_at < 0.42)
                })
                .filter_map(|(target, other)| {
                    let alignment = super::rocket_target_visible(map, &eye, other.walker.position)?;
                    let keep = fighter.rocket_lock.is_some_and(|(previous, deaths, _)| {
                        previous == target && deaths == other.deaths
                    });
                    Some((target, other.deaths, alignment, keep))
                })
                .max_by(|a, b| a.3.cmp(&b.3).then(a.2.total_cmp(&b.2)));
            let fighter = &mut self.fighters[id];
            let previous = fighter.rocket_locked;
            fighter.rocket_lock = candidate.map(|(target, deaths, _, keep)| {
                let since = fighter
                    .rocket_lock
                    .filter(|_| keep)
                    .map_or(self.time, |(_, _, since)| since);
                (target, deaths, since)
            });
            fighter.rocket_locked = fighter
                .rocket_lock
                .is_some_and(|(_, _, since)| self.time - since >= super::ROCKET_LOCK_TIME);
            if id == 0
                && previous != fighter.rocket_locked
                && let Some(art) = map.arsenal.get(&Weapon::Rocket)
            {
                sounds.extend(art.rocket_lock[usize::from(previous)].iter().cloned());
            }
        }
    }

    fn fire_hammer(
        &mut self,
        map: &Map,
        id: usize,
        input: Command,
        hits: &mut Vec<Hit>,
        sounds: &mut SoundEvents,
    ) {
        let fighter = &self.fighters[id];
        let camera = fighter.camera(map);
        let alternate = fighter.hammer_charge.is_none() && input.alternate && !input.primary;
        let forward = camera.look_direction();
        let charge = fighter
            .hammer_charge
            .map_or(0.0, |since| (self.time - since) * 0.75);
        let contact = charge > 1.0
            && map.collision.ray(camera.position, forward * 25.0).is_none()
            && (nearest_hit(
                &self.fighters,
                id,
                camera.position,
                forward * 25.0,
                [0.0; 2],
            )
            .is_some()
                || self
                    .objective_target(map, id, camera.position, forward * 25.0)
                    .is_some());
        let fighter = &mut self.fighters[id];
        let art = map.arsenal.get(&Weapon::Hammer);
        if (input.primary && !contact) || (fighter.hammer_charge.is_none() && !alternate) {
            if input.primary && fighter.hammer_charge.is_none() && self.time >= fighter.ready_at {
                fighter.hammer_charge = Some(self.time);
                let wave = art.and_then(|art| art.load_sound.as_ref()).cloned();
                if id == 0 {
                    sounds.extend(wave);
                } else {
                    sounds.extend_at(wave, camera.position, CONTACT_SOUND_RADIUS, 0.75);
                }
            }
            return;
        }
        if self.time < fighter.ready_at {
            return;
        }
        fighter.hammer_charge = None;
        fighter.ready_at =
            self.time + art.map_or(0.82, |art| art.primary_motion.duration().max(0.82));
        fighter.fired_at = self.time;
        fighter.fired_count = fighter.fired_count.wrapping_add(1);
        fighter.last_alt = alternate;
        fighter.protected_until = fighter.protected_until.min(self.time);
        let scale = if fighter.amp_left(self.time) > 0.0 {
            3
        } else {
            1
        };
        super::emit_shot_sound(
            map,
            Weapon::Hammer,
            alternate,
            (id != 0).then_some(camera.position),
            sounds,
        );
        if alternate {
            self.shock.deflect(map, &camera);
            for bolt in self
                .bolts
                .iter_mut()
                .filter(|bolt| bolt.gel.is_none() && bolt.pilot.is_none())
            {
                if let Some(velocity) =
                    super::hammer_deflection(map, &camera, bolt.position, bolt.velocity)
                {
                    bolt.velocity = velocity;
                    bolt.seeking = None;
                }
            }
        }
        let (start, delta, wall) = super::hammer_trace(map, &camera, alternate);
        let pawn = nearest_hit(&self.fighters, id, start, delta, [0.0; 2]);
        if let Some((at, objective)) = self.objective_target(map, id, start, delta)
            && pawn.is_none_or(|(_, other)| at < other)
        {
            let offset = start + delta * at - camera.position;
            let damage = super::hammer_damage(alternate, offset.dot(offset).sqrt(), charge);
            self.damage_objective(map, id, objective, damage * scale, "impact");
        } else if let Some((victim, at)) = pawn {
            let offset = start + delta * at - camera.position;
            let damage = super::hammer_damage(alternate, offset.dot(offset).sqrt(), charge);
            let teammate = allied(self.fighters[id].team, self.fighters[victim].team);
            let impulse = if teammate {
                let force = if alternate {
                    30_000.0 * offset.dot(offset).sqrt() / 180.0
                } else if damage > 0 {
                    66_000.0 * charge.min(1.5)
                } else {
                    0.0
                };
                forward * (force / map.collision.profile.mass.max(1.0))
            } else {
                forward * (f32::from(damage) * 3.4)
            };
            hits.push(Hit {
                point: Some(start + delta * at),
                kind: HitKind::Hammer,
                bypass_armor: false,
                victim,
                owner: Some(id),
                damage: damage * scale,
                impulse,
            });
        } else if let Some((point, normal)) = wall {
            let offset = point - camera.position;
            let (damage, momentum) =
                super::hammer_wall_hit(alternate, offset.dot(offset).sqrt(), forward, charge);
            self.fighters[id]
                .walker
                .apply_self_damage_momentum(momentum, map.collision.profile);
            hits.push(Hit {
                point: None,
                kind: HitKind::Impact,
                bypass_armor: false,
                victim: id,
                owner: Some(id),
                damage: damage * scale,
                impulse: Vec3::default(),
            });
            let spark = point + normal * 2.0;
            self.hammer_effects.push(super::Effect {
                origin: spark,
                end: spark,
                color: 0xffbd78,
                expires: self.time + 0.16,
            });
        }
    }

    #[cfg(test)]
    fn fire(
        &mut self,
        map: &Map,
        id: usize,
        input: Command,
        hits: &mut Vec<Hit>,
        sounds: &mut SoundEvents,
    ) {
        self.fire_step(map, id, input, 1.0 / 120.0, hits, sounds);
    }

    fn fire_step(
        &mut self,
        map: &Map,
        id: usize,
        input: Command,
        dt: f32,
        hits: &mut Vec<Hit>,
        sounds: &mut SoundEvents,
    ) {
        let fighter = &mut self.fighters[id];
        if fighter.health == 0 {
            return;
        }
        let requested = input.preferred.or_else(|| {
            fighter
                .inventory
                .select(fighter.weapon, input.slot, input.cycle)
        });
        if let Some(weapon) = requested.filter(|&weapon| weapon != fighter.weapon) {
            fighter.equip(&map.arsenal, weapon, self.time, sounds, id == 0);
            return;
        }
        if !fighter.has_weapon() {
            return;
        }
        if fighter.wait_for_fire_release {
            if input.primary || input.alternate {
                return;
            }
            fighter.wait_for_fire_release = false;
        }
        let weapon = fighter.weapon;
        if weapon == Weapon::Translocator {
            self.use_translocator(map, id, input, hits, sounds);
            return;
        }
        let held_alt = input.alternate && !input.primary;
        let holding = input.primary || input.alternate;
        fighter.zoom.update(held_alt, dt, weapon == Weapon::Sniper);
        if weapon == Weapon::Hammer {
            self.fire_hammer(map, id, input, hits, sounds);
            return;
        }
        let mut forced_alt = false;
        let dual = fighter.dual_enforcers();
        let offhand_pending = dual && fighter.enforcer_next_hand == 1;
        if weapon == Weapon::Enforcer {
            let art = map.arsenal.get(&weapon);
            if fighter.enforcer_windup.is_some() {
                if self.time < fighter.ready_at {
                    return;
                }
                fighter.enforcer_windup = None;
                forced_alt = true;
            } else if self.time >= fighter.ready_at {
                let repeating = fighter.last_alt
                    && fighter.enforcer_recover.is_none()
                    && fighter.fired_at.is_finite();
                if repeating
                    && (!held_alt || fighter.inventory.ammo(weapon) == 0)
                    && !offhand_pending
                {
                    fighter.enforcer_recover = Some(self.time);
                    if dual {
                        fighter.dual_alt_recovered = Some(self.time);
                    }
                    fighter.enforcer_accuracy = [0.4; 2];
                    fighter.ready_at = self.time + art.map_or(0.0, |art| art.attack_end.duration());
                    return;
                }
                if held_alt && !repeating && !offhand_pending && fighter.inventory.ammo(weapon) > 0
                {
                    let duration = art.map_or(0.0, |art| art.attack_start.duration());
                    fighter.enforcer_recover = None;
                    if dual {
                        fighter.dual_alt_started = Some(self.time);
                    }
                    if duration > 0.0 {
                        fighter.enforcer_windup = Some(self.time);
                        fighter.ready_at = self.time + duration;
                        return;
                    }
                }
            }
        }
        if let Some((alt, _)) = fighter.pulse
            && (!holding
                || alt != held_alt
                || (fighter.inventory.ammo(weapon) == 0 && self.time >= fighter.ready_at))
        {
            fighter.pulse = None;
            fighter.pulse_ended = Some((alt, self.time));
            if !alt {
                let wave = map
                    .arsenal
                    .get(&weapon)
                    .and_then(|art| art.load_sound.clone());
                if id == 0 {
                    sounds.extend(wave);
                } else {
                    sounds.extend_at(wave, fighter.walker.position, CONTACT_SOUND_RADIUS, 0.75);
                }
            }
        }
        if !holding || fighter.inventory.ammo(weapon) == 0 {
            fighter.stop_minigun(&map.arsenal, self.time, sounds, id == 0);
        }
        let input_holds = |alt: bool| {
            if alt {
                input.alternate && !input.primary
            } else {
                input.primary
            }
        };
        if fighter.charge_locked.is_some_and(|alt| !input_holds(alt)) {
            fighter.charge_locked = None;
        }
        let ammo = fighter.inventory.ammo(weapon);
        let (alt, mut shot, units, shape) = if let Some(mut charge) = fighter.charge {
            let alt = charge.alternate;
            let shot = arsenal::shot(weapon, alt);
            let growing = matches!(charge.profile.shape, ChargeShape::Grow);
            let held = if growing {
                input.alternate
            } else {
                input_holds(alt)
            };
            let cap = charge.profile.max_units.min(ammo / shot.ammo.max(1));
            let art = map.arsenal.get(&weapon);
            let rocket = art.and_then(|art| art.rocket.as_ref());
            let units = charge.profile.units(rocket, self.time - charge.since, cap);
            if held && (growing || units < cap) {
                if weapon == Weapon::Rocket
                    && let Some(art) = art
                    && let Some(rocket) = rocket
                {
                    let (slot, rotating, _) = charge.rocket_phase(rocket, self.time, ammo);
                    if charge.rocket_cue != Some((slot, rotating)) {
                        charge.rocket_cue = Some((slot, rotating));
                        fighter.charge = Some(charge);
                        let wave = if rotating {
                            rocket.rotate_sound.clone()
                        } else {
                            art.load_sound.clone()
                        };
                        if id == 0 {
                            sounds.extend(wave);
                        } else {
                            sounds.extend_at(
                                wave,
                                fighter.walker.position,
                                CONTACT_SOUND_RADIUS,
                                0.75,
                            );
                        }
                    }
                }
                return;
            }
            fighter.charge = None;
            if id != 0 && !held && !input.release_charge {
                return; // The bot lost its shot and deliberately aborted.
            }
            if units == 0 {
                return;
            }
            fighter.charge_locked = held.then_some(alt);
            (alt, shot, units, Some(charge.profile.shape))
        } else {
            if self.time < fighter.ready_at || !(holding || forced_alt || offhand_pending) {
                return;
            }
            let mut alt = if offhand_pending {
                fighter.last_alt
            } else {
                held_alt || forced_alt
            };
            let mut shot = arsenal::shot(weapon, alt);
            if matches!(shot.path, Path::Zoom) {
                return;
            }
            if ammo < shot.ammo {
                alt = false;
                shot = arsenal::shot(weapon, false);
            }
            if ammo >= shot.ammo
                && let Some(profile) = arsenal::charge_profile(weapon, alt)
            {
                if fighter.charge_locked == Some(alt) {
                    return;
                }
                fighter.charge = Some(Charge {
                    since: self.time,
                    alternate: alt,
                    profile,
                    rocket_cue: (weapon == Weapon::Rocket).then_some((0, true)),
                });
                let wave = map.arsenal.get(&weapon).and_then(|art| {
                    if weapon == Weapon::Rocket {
                        art.rocket
                            .as_ref()
                            .and_then(|rocket| rocket.rotate_sound.clone())
                    } else {
                        art.load_sound.clone()
                    }
                });
                if weapon == Weapon::Bio {
                    sounds.bio_charge(wave, id, (id != 0).then_some(fighter.walker.position));
                } else if id == 0 {
                    sounds.extend(wave);
                } else {
                    sounds.extend_at(wave, fighter.walker.position, CONTACT_SOUND_RADIUS, 0.75);
                }
                return;
            }
            (alt, shot, 1, None)
        };
        shot.ammo = shot.ammo.saturating_mul(units);
        if !fighter.inventory.spend(weapon, shot.ammo) {
            let fallback = fighter.inventory.preferred(560.0);
            fighter.equip(&map.arsenal, fallback, self.time, sounds, id == 0);
            return;
        }
        let hand = if dual { fighter.enforcer_next_hand } else { 0 };
        if weapon == Weapon::Enforcer {
            fighter.enforcer_hands[hand] = (self.time, alt);
            fighter.enforcer_next_hand =
                usize::from(dual && hand == 0 && fighter.inventory.ammo(weapon) > 0);
        }
        fighter.fired_at = self.time;
        if fighter.protected_until.is_finite() {
            fighter.protected_until = fighter.protected_until.min(self.time);
        }
        fighter.fired_count = fighter.fired_count.wrapping_add(1);
        fighter.fired_units = units as u8;
        fighter.last_alt = alt;
        if weapon == Weapon::Enforcer {
            if !dual || alt {
                fighter.enforcer_recover = None;
            }
            if !alt {
                fighter.enforcer_accuracy = [0.4; 2];
            }
        }
        let pulse_alt = weapon == Weapon::Pulse && alt;
        if weapon == Weapon::Pulse {
            fighter.pulse.get_or_insert((alt, self.time));
            fighter.pulse_ended = None;
        }
        fighter.minigun_firing = weapon == Weapon::Minigun;
        fighter.minigun_stopped_at = None;
        let mut seed = self.time.to_bits().rotate_left(5) ^ (id as u32).wrapping_mul(0x9e37_79b9);
        let mut jitter = || ballistics::jitter(&mut seed);
        let mut bullet = ballistics::BulletProfile::for_weapon(
            map,
            weapon,
            alt,
            &mut fighter.enforcer_accuracy[hand],
            &mut jitter,
        );
        if dual && let Some(bullet) = &mut bullet {
            bullet.dual_enforcer(hand);
        }
        let pause = if id == 0 {
            0.0
        } else {
            self.rules.difficulty.combat().fire_pause
                * (0.8 + 0.2 * ai::shot_bias(id, fighter.fired_count)[0])
        };
        let interval = bullet
            .as_ref()
            .map(|bullet| bullet.interval)
            .or_else(|| super::shot_interval(map, weapon, alt))
            .or_else(|| {
                (weapon == Weapon::Rocket).then(|| {
                    let rocket = map.arsenal.get(&weapon).and_then(|art| art.rocket.as_ref());
                    RocketAnimations::recovery(
                        rocket,
                        units as u8,
                        fighter.inventory.ammo(weapon) > 0,
                    )
                })
            })
            .unwrap_or(shot.interval);
        // The master schedules the other Enforcer 0.20 seconds into its fire state.
        let delay = if dual && fighter.enforcer_next_hand == 1 {
            ENFORCER_OFFHAND_DELAY
        } else if dual && hand == 1 {
            (interval - ENFORCER_OFFHAND_DELAY).max(1.0 / 120.0) + pause
        } else {
            interval + pause
        };
        fighter.ready_at = self.time + delay;
        let aim = fighter.camera(map);
        let case_origin = bullet
            .is_some()
            .then(|| map.arsenal.get(&weapon))
            .flatten()
            .and_then(|art| {
                let art = if hand == 1 {
                    art.enforcer_offhand.as_deref()?
                } else {
                    art
                };
                let pose = if dual {
                    fighter.enforcer_hand_pose(art, hand, self.time)
                } else {
                    fighter.weapon_pose(art, self.time)
                };
                pose.edge_center(art.case_triangle?)
            })
            .filter(|point| point.0 > 0.0);
        let start = aim.position;
        let direction = aim.look_direction();
        let boosted = fighter.amp_left(self.time) > 0.0;
        let grow = matches!(shape, Some(ChargeShape::Grow));
        let damage = bullet.as_ref().map_or(shot.damage, |bullet| bullet.damage);
        let base_damage = damage;
        let damage = base_damage.saturating_mul(if boosted { 3 } else { 1 });
        if !matches!(weapon, Weapon::Pulse | Weapon::Minigun) {
            super::emit_shot_sound(map, weapon, alt, (id != 0).then_some(start), sounds);
        }
        if boosted {
            let warning = usize::from(fighter.amp_left(self.time) < 5.0);
            sounds.extend_at(
                map.powerups.amp_fire[warning].iter().cloned(),
                start,
                CONTACT_SOUND_RADIUS,
                0.9,
            );
        }

        match shot.path {
            Path::Missile {
                kind,
                blast,
                gravity,
                rebounds,
            } => {
                let guided = id == 0 && shot.guided;
                let flak = (kind == ordnance::Kind::Chunk)
                    .then(|| ordnance::flak_pattern(&aim, &mut jitter));
                let count = if let Some(pattern) = &flak {
                    pattern.len() as u16
                } else if matches!(shape, Some(ChargeShape::Volley)) {
                    units
                } else {
                    1
                };
                for index in 0..count {
                    let spread = f32::from(index) - f32::from(count - 1) * 0.5;
                    let aim_direction = unit(direction + aim.right() * (spread * 0.09));
                    let variation = if kind == super::ordnance::Kind::Pulse {
                        fighter.fired_count.saturating_sub(1) as f32 * 1.8
                    } else if kind == ordnance::Kind::Grenade {
                        (jitter() + 1.0) * 0.5
                    } else {
                        0.0
                    };
                    let (aim_direction, variation, lateral) =
                        flak.as_ref()
                            .map_or((aim_direction, variation, spread * 7.0), |pattern| {
                                let (aim_direction, variation) = pattern[usize::from(index)];
                                (aim_direction, variation, 0.0)
                            });
                    let art = &map.ordnance[kind as usize];
                    let base_scale = art.scale.unwrap_or(2.0).max(0.01);
                    let draw_scale = if grow {
                        1.0 + 0.8 * f32::from(units).min(4.1)
                    } else {
                        base_scale
                    };
                    let damage = art.damage.unwrap_or(f32::from(base_damage))
                        * if kind.bio() { draw_scale } else { 1.0 };
                    let damage = (damage as u16).saturating_mul(if boosted { 3 } else { 1 });
                    let offset = kind.launch_offset(&aim, lateral, variation);
                    let position = map
                        .collision
                        .ray_surface(start, offset)
                        .map_or(start + offset, |(point, normal)| point + normal * 0.5);
                    let flight_audio = (kind == ordnance::Kind::Rocket).then(|| {
                        self.projectile_sequence += 1;
                        self.projectile_sequence
                    });
                    self.bolts.push(Bolt {
                        owner: id,
                        position,
                        velocity: kind.launch_velocity(art, aim_direction, variation),
                        born: self.time,
                        expires: self.time
                            + if guided {
                                guidance::FLIGHT_TIME
                            } else if kind == ordnance::Kind::Rocket {
                                art.lifetime.unwrap_or(6.0)
                            } else if kind == ordnance::Kind::Chunk {
                                ordnance::FLAK_CHUNK_LIFETIME
                            } else if rebounds > 0 && gravity > 0.0 {
                                2.35
                            } else {
                                4.0
                            },
                        payload: ProjectilePayload {
                            kind,
                            damage,
                            blast: if kind.bio() {
                                (75.0 * draw_scale).min(250.0)
                            } else {
                                blast
                            },
                            gravity,
                            rebounds,
                            scale: if kind.bio() {
                                draw_scale / base_scale
                            } else {
                                1.0
                            },
                        },
                        pilot: guided.then(|| Pilot::new(&aim)),
                        next_trail: self.time + if kind.warhead() { 0.3 } else { 0.0 },
                        gel: None,
                        gel_trigger: None,
                        flight_audio,
                        seeking: (kind == ordnance::Kind::Rocket && fighter.rocket_locked)
                            .then(|| {
                                fighter.rocket_lock.map(|(target, deaths, _)| {
                                    (target, deaths, aim_direction, self.time + 0.1)
                                })
                            })
                            .flatten(),
                    });
                }
            }
            Path::Trace { range } => {
                let beam = pulse_alt.then(|| PulseBeam::trace(map, &aim, self.time));
                let (start, delta) = match (&bullet, &beam) {
                    (Some(profile), _) => profile.ray(&aim, &mut jitter),
                    (_, Some(beam)) if beam.blocked => return,
                    (_, Some(beam)) => (beam.start, beam.end - beam.start),
                    _ => (start, direction * range),
                };
                let wall = if beam.is_none() {
                    map.collision.ray_surface(start, delta)
                } else {
                    None
                };
                let end = wall.map_or(start + delta, |(point, _)| point);
                let clipped = end - start;
                let target = nearest_hit(&self.fighters, id, start, clipped, [0.0, 0.0]);
                let projectile = self.closest_explosive(map, start, clipped);
                let module = (!pulse_alt)
                    .then(|| self.translocator_hit(map, id, start, clipped))
                    .flatten();
                let objective = (!pulse_alt)
                    .then(|| self.objective_target(map, id, start, clipped))
                    .flatten()
                    .filter(|&(at, _)| {
                        target.is_none_or(|(_, other)| at < other)
                            && projectile.is_none_or(|(_, other)| at < other)
                            && module.is_none_or(|(_, other)| at < other)
                    });
                let intercepted = projectile.filter(|&(_, at)| {
                    objective.is_none()
                        && target.is_none_or(|(_, victim_at)| at < victim_at)
                        && module.is_none_or(|(_, other)| at < other)
                });
                let fraction = if let Some((at, objective)) = objective {
                    self.damage_objective(map, id, objective, damage, "shot");
                    at
                } else if let Some((projectile, at)) = intercepted {
                    self.intercept(map, projectile, id, hits, sounds);
                    at
                } else if let Some((owner, at)) =
                    module.filter(|&(_, at)| target.is_none_or(|(_, victim_at)| at < victim_at))
                {
                    self.damage_translocator(
                        map,
                        owner,
                        id,
                        damage,
                        unit(delta) * (3.4 * f32::from(base_damage)),
                    );
                    at
                } else if let Some((victim, at)) = target
                    && !pulse_alt
                {
                    let point = start + clipped * at;
                    if bullet.is_some() {
                        sounds.extend_at(
                            map.ballistics.flesh.iter().cloned(),
                            point,
                            CONTACT_SOUND_RADIUS,
                            1.0,
                        );
                    }
                    let headshot = weapon == Weapon::Sniper
                        && point.2 - self.fighters[victim].walker.position.2 > 0.62 * PLAYER_HEIGHT;
                    hits.push(Hit {
                        point: Some(point),
                        kind: if headshot {
                            HitKind::Headshot
                        } else if bullet.is_some() {
                            HitKind::Shot
                        } else {
                            HitKind::Impact
                        },
                        bypass_armor: false,
                        victim,
                        owner: Some(id),
                        damage: if headshot {
                            if boosted { 300 } else { 100 }
                        } else {
                            damage
                        },
                        impulse: unit(delta) * (f32::from(base_damage) * 3.4),
                    });
                    at
                } else {
                    if !pulse_alt
                        && let Some(round) = &mut self.assault
                        && let Some((_, _, hull)) =
                            map.collision.projectile_contact(start, delta, 0.0, 0.0)
                        && let Some(event) = map
                            .movers
                            .iter()
                            .find_map(|mover| mover.damage_event(hull, damage))
                    {
                        round.emit(
                            self.time,
                            event,
                            self.fighters[id].team == Some(round.attack_team),
                        );
                    }
                    1.0
                };
                if bullet.is_some() {
                    self.ballistics.bullet(
                        map,
                        &mut self.decals,
                        &aim,
                        weapon,
                        self.time,
                        ballistics::Bullet {
                            start,
                            delta,
                            visible: clipped * fraction,
                            wall: wall.filter(|_| {
                                target.is_none()
                                    && intercepted.is_none()
                                    && objective.is_none()
                                    && module.is_none()
                            }),
                            case_origin,
                        },
                        &mut self.fighters[id].bullet_cadence,
                        sounds,
                        &mut jitter,
                    );
                }
            }
            Path::Shock => {
                let now = self.time;
                let mut shock = std::mem::take(&mut self.shock);
                let (blast, combo) = shock.fire_at(
                    map,
                    &aim,
                    id,
                    alt,
                    now,
                    &mut ShockTargets {
                        game: self,
                        map,
                        hits,
                    },
                    sounds,
                );
                self.shock = shock;
                if combo {
                    self.fighters[id].inventory.spend(Weapon::Shock, 2);
                }
                if let Some(blast) = blast {
                    self.shock_blast(map, id, blast, hits);
                }
            }
            Path::Zoom => unreachable!(),
        }
    }

    fn shock_damage_scale(&self, owner: usize) -> u16 {
        if self.fighters[owner].amp_left(self.time) > 0.0 {
            3
        } else {
            1
        }
    }

    fn update_beam_damage(&mut self, map: &Map, dt: f32, hits: &mut Vec<Hit>) {
        for id in 0..self.fighters.len() {
            let fighter = &self.fighters[id];
            let beam = fighter
                .pulse
                .filter(|(alternate, _)| *alternate && fighter.health > 0);
            if beam.is_none() && fighter.beam_contact.is_none() && fighter.objective_beam.is_none()
            {
                continue;
            }
            let camera = fighter.camera(map);
            let beam = beam.map(|(_, since)| PulseBeam::trace(map, &camera, since));
            let mut objective = None;
            let target = beam.as_ref().and_then(|beam| {
                let delta = beam.end - beam.start;
                if beam.blocked {
                    return None;
                }
                let block = self
                    .closest_explosive(map, beam.start, delta)
                    .map_or(1.0, |(_, at)| at);
                let pawn = nearest_hit(&self.fighters, id, beam.start, delta, [0.0, 0.0])
                    .filter(|&(_, at)| at <= block);
                if let Some((at, hit)) = self.objective_target(map, id, beam.start, delta)
                    && at <= block
                    && pawn.is_none_or(|(_, other)| at < other)
                {
                    objective = Some(hit);
                    None
                } else {
                    pawn.map(|(victim, _)| (victim, self.fighters[victim].deaths))
                }
            });
            let boost = if fighter.amp_left(self.time) > 0.0 {
                3
            } else {
                1
            };
            let previous = fighter.beam_contact;
            let mut emit = |victim, duration| {
                let damage = (PulseBeam::DAMAGE_PER_SECOND * duration) as u16 * boost;
                if damage > 0 {
                    hits.push(Hit {
                        point: None,
                        kind: HitKind::Impact,
                        victim,
                        owner: Some(id),
                        damage,
                        bypass_armor: false,
                        impulse: camera.look_direction()
                            * (8_500.0 * duration / map.collision.profile.mass.max(1.0)),
                    });
                }
            };
            if let Some((victim, life, duration)) = previous
                && Some((victim, life)) != target
                && self.fighters[victim].deaths == life
            {
                emit(victim, duration);
            }
            let fighter = &mut self.fighters[id];
            if beam.is_none() {
                fighter.beam_last_hit = f32::NEG_INFINITY;
            }
            fighter.beam_contact = target.map(|(victim, life)| {
                let same = previous
                    .filter(|&(other, generation, _)| (other, generation) == (victim, life));
                if previous.is_none() {
                    emit(victim, (0.5 * (self.time - fighter.beam_last_hit)).min(0.1));
                }
                fighter.beam_last_hit = self.time;
                let mut duration = same.map_or(0.0, |(_, _, seconds)| seconds) + dt;
                if duration > 0.22 {
                    emit(victim, duration);
                    duration = 0.0;
                }
                (victim, life, duration)
            });
            let previous = fighter.objective_beam;
            fighter.objective_beam = objective.map(|target| {
                let prior = previous
                    .filter(|&(last, _)| last == target)
                    .map_or(0.0, |(_, duration)| duration);
                let duration = prior + dt;
                (target, if duration >= 0.22 { 0.0 } else { duration })
            });
            if let Some((last, duration)) = previous {
                let contact = if Some(last) == objective {
                    if duration + dt >= 0.22 {
                        duration + dt
                    } else {
                        0.0
                    }
                } else {
                    duration
                };
                if contact > 0.0 {
                    self.damage_objective(
                        map,
                        id,
                        last,
                        (PulseBeam::DAMAGE_PER_SECOND * contact) as u16 * boost,
                        "jolted",
                    );
                }
            }
        }
    }

    fn shock_blast(&mut self, map: &Map, owner: usize, blast: shock::Blast, hits: &mut Vec<Hit>) {
        let scale = self.shock_damage_scale(owner);
        self.objective_blast(map, owner, &blast, scale, "jolted");
        self.blast_translocators(map, owner, &blast, scale);
        for (victim, fighter) in self.fighters.iter().enumerate().filter(|(_, fighter)| {
            fighter.health > 0 || (fighter.fell_at.is_some() && !fighter.gibbed)
        }) {
            if let Some((damage, momentum)) =
                blast.hit_player(&map.collision, fighter.walker.position)
            {
                hits.push(Hit {
                    point: None,
                    kind: HitKind::Impact,
                    owner: Some(owner),
                    victim,
                    damage: damage.saturating_mul(scale),
                    impulse: momentum * map.collision.profile.mass.max(1.0).recip(),
                    bypass_armor: false,
                });
            }
        }
    }

    fn closest_explosive(&self, map: &Map, start: Vec3, delta: Vec3) -> Option<(usize, f32)> {
        self.bolts
            .iter()
            .enumerate()
            .filter(|(_, bolt)| bolt.payload.blast > 0.0)
            .filter_map(|(index, bolt)| {
                let art = &map.ordnance[bolt.payload.kind as usize];
                let at = cylinder_hit(
                    start - bolt.position,
                    delta,
                    art.collision_radius.max(4.0) * bolt.payload.scale,
                    art.collision_height.max(4.0) * bolt.payload.scale,
                )?;
                (at < 1.0).then_some((index, at))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn intercept(
        &mut self,
        map: &Map,
        index: usize,
        owner: usize,
        hits: &mut Vec<Hit>,
        sounds: &mut SoundEvents,
    ) {
        let bolt = &mut self.bolts[index];
        if bolt.payload.kind.bio() {
            bolt.trigger_gel(self.time);
        } else {
            let bolt = self.bolts.swap_remove(index);
            self.detonate(
                map,
                vec![Detonation {
                    position: bolt.position,
                    owner,
                    payload: bolt.payload,
                    wave_offset: None,
                }],
                hits,
                sounds,
            );
        }
    }

    fn tick_defenses(&mut self, map: &Map, dt: f32, sounds: &mut SoundEvents) {
        let Some(round) = &mut self.assault else {
            return;
        };
        let warheads: Vec<_> = self
            .bolts
            .iter()
            .filter(|bolt| bolt.payload.kind.warhead() && self.time < bolt.expires)
            .map(|bolt| {
                let art = &map.ordnance[bolt.payload.kind as usize];
                let age = self.time - bolt.born;
                turrets::Warhead {
                    id: turrets::WarheadId {
                        owner: bolt.owner,
                        born: bolt.born,
                    },
                    position: bolt.position,
                    velocity: bolt.velocity,
                    collision: [
                        art.collision_radius.max(4.0) * bolt.payload.scale,
                        art.collision_height.max(4.0) * bolt.payload.scale,
                    ],
                    warning: (age / 0.6).floor() > ((age - dt).max(0.0) / 0.6).floor(),
                }
            })
            .collect();
        let (hits, interceptions) = round.defenses.tick(
            map,
            &self.fighters,
            round.attack_team,
            self.time,
            dt,
            if self.rules.difficulty == Difficulty::Easy {
                0.55
            } else {
                1.0
            },
            &warheads,
            &mut self.shock,
            &mut self.ballistics,
            &mut self.decals,
            sounds,
        );
        let mut blasts = Vec::new();
        for id in interceptions {
            if let Some(index) = self.bolts.iter().position(|bolt| {
                bolt.payload.kind.warhead() && bolt.owner == id.owner && bolt.born == id.born
            }) {
                self.intercept(map, index, id.owner, &mut blasts, sounds);
            }
        }
        for hit in blasts {
            self.apply_hit(map, hit, sounds);
        }
        for hit in hits {
            self.apply_hit_from(map, hit, sounds, true);
        }
    }

    fn move_bolts(&mut self, map: &Map, dt: f32, hits: &mut Vec<Hit>, sounds: &mut SoundEvents) {
        self.intercept_warheads(map, dt, hits, sounds);
        let mut detonations = Vec::new();
        let mut fragments = Vec::new();
        self.rocket_trails.expire(self.time);
        self.warhead_smoke.expire(self.time);
        self.bolts.retain_mut(|bolt| {
            let payload = &mut bolt.payload;
            let art = &map.ordnance[payload.kind as usize];
            let expired =
                self.time >= bolt.expires || bolt.gel_trigger.is_some_and(|due| self.time >= due);
            if let Some(surface) = &mut bolt.gel {
                if let Some((index, offset)) = surface.base {
                    bolt.position = map.movers[index].offset + offset;
                }
                if expired {
                    detonations.push(Detonation {
                        position: bolt.position,
                        owner: bolt.owner,
                        payload: *payload,
                        wave_offset: None,
                    });
                    return false;
                }
                let origin = bolt.position + surface.normal * 5.0;
                let splash = &map.ordnance[ordnance::Kind::Splash as usize];
                let draw_scale = splash.scale.unwrap_or(2.0);
                let amp = if self.fighters[bolt.owner].amp_left(self.time) > 0.0 {
                    3
                } else {
                    1
                };
                for _ in 0..surface.splashes.min(2) {
                    surface.splashes -= 1;
                    let (position, velocity, lifetime) = ordnance::bio_splash(
                        map,
                        bolt.position,
                        origin,
                        bolt.born,
                        surface.splashes,
                    );
                    fragments.push(Bolt {
                        owner: bolt.owner,
                        position,
                        velocity,
                        born: self.time,
                        expires: self.time + lifetime,
                        payload: ProjectilePayload {
                            kind: ordnance::Kind::Splash,
                            damage: ((splash.damage.unwrap_or(20.0) * draw_scale) as u16)
                                .saturating_mul(amp),
                            blast: (75.0 * draw_scale).min(250.0),
                            gravity: 1.0,
                            rebounds: 0,
                            scale: 1.0,
                        },
                        pilot: None,
                        next_trail: self.time,
                        gel: None,
                        gel_trigger: None,
                        flight_audio: None,
                        seeking: None,
                    });
                }
                let touching = self.fighters.iter().any(|fighter| {
                    let delta = fighter.walker.position - bolt.position;
                    fighter.health > 0
                        && delta.0.hypot(delta.1) <= PLAYER_RADIUS + art.collision_radius
                        && delta.2.abs() <= PLAYER_HEIGHT + art.collision_height
                        && map.collision.ray(bolt.position, delta).is_none()
                });
                if touching {
                    bolt.trigger_gel(self.time);
                }
                return true;
            }
            let zone = map.collision.regions.at(bolt.position);
            if payload.kind == ordnance::Kind::Rocket && self.time < bolt.expires {
                let mut direction = unit(bolt.velocity);
                if let Some((target, deaths, initial, next)) = &mut bolt.seeking
                    && self.time >= *next
                {
                    *next = self.time + 0.1;
                    let fighter = &self.fighters[*target];
                    let offset = fighter.walker.position - bolt.position;
                    let aim = unit(offset);
                    if fighter.health > 0
                        && fighter.deaths == *deaths
                        && aim.dot(*initial) > 0.0
                        && map.collision.ray(bolt.position, offset).is_none()
                    {
                        direction = unit(direction + aim * 0.5);
                    }
                }
                self.rocket_trails.emit(
                    map,
                    bolt.position,
                    direction,
                    self.time,
                    bolt.born,
                    &mut bolt.next_trail,
                );
                let acceleration = if bolt.seeking.is_some() { 25.0 } else { 50.0 };
                bolt.velocity = direction
                    * (bolt.velocity.dot(bolt.velocity).sqrt() + acceleration * dt).min(1600.0);
            }
            if payload.kind.warhead() && self.time < bolt.expires {
                self.warhead_smoke.emit(
                    map,
                    payload.kind,
                    bolt.position,
                    unit(bolt.velocity),
                    self.time,
                    &mut bolt.next_trail,
                );
            }
            let chunk = payload.kind == ordnance::Kind::Chunk;
            if chunk && self.time >= bolt.expires {
                return false;
            }
            let ricocheted = chunk && payload.rebounds < ordnance::FLAK_CHUNK_REBOUNDS;
            let gravity = if ricocheted { 1.0 } else { payload.gravity };
            bolt.velocity = bolt.velocity + zone.gravity * (gravity * dt);
            let delta = bolt.velocity * dt;
            let radius = art.collision_radius.max(0.0) * payload.scale;
            let height = art.collision_height.max(0.0) * payload.scale;
            let contact = map
                .collision
                .projectile_contact(bolt.position, delta, radius, height);
            let wall = contact.map(|(point, normal, _)| (point, normal));
            let end = wall.map_or(bolt.position + delta, |(point, _)| point);
            let target = nearest_hit(
                &self.fighters,
                if ricocheted { usize::MAX } else { bolt.owner },
                bolt.position,
                end - bolt.position,
                [radius, height],
            );
            let mut objective_impact = None;
            if !expired
                && bolt.owner == 0
                && let Some((training, data)) =
                    self.dm_training.as_mut().zip(map.dm_training.as_ref())
                && let Some((at, index)) = training.trace(data, bolt.position, end - bolt.position)
                && target.is_none_or(|(_, other)| at < other)
            {
                objective_impact = Some(bolt.position + (end - bolt.position) * at);
                if payload.blast == 0.0 {
                    training.damage(
                        data,
                        index,
                        payload.damage,
                        self.time,
                        unit(bolt.velocity)
                            * art.momentum.unwrap_or(f32::from(payload.damage) * 3.4),
                        art.damage_type.as_deref().unwrap_or(""),
                    );
                    sounds.extend_at(
                        art.contact.iter().cloned(),
                        objective_impact.unwrap(),
                        CONTACT_SOUND_RADIUS,
                        1.0,
                    );
                    return false;
                }
            }
            if !expired && let Some((round, data)) = self.assault.as_mut().zip(map.assault.as_ref())
            {
                let attacker = self.fighters[bolt.owner].team == Some(round.attack_team);
                if let Some((at, objective)) =
                    round.trace(data, bolt.position, end - bolt.position, attacker)
                    && target.is_none_or(|(_, other)| at < other)
                {
                    objective_impact = Some(bolt.position + (end - bolt.position) * at);
                    if payload.blast == 0.0 {
                        round.damage(
                            data,
                            objective,
                            payload.damage,
                            self.time,
                            attacker,
                            art.damage_type.as_deref().unwrap_or(""),
                        );
                        sounds.extend_at(
                            art.contact.iter().cloned(),
                            objective_impact.unwrap(),
                            CONTACT_SOUND_RADIUS,
                            1.0,
                        );
                        return false;
                    }
                }
            }
            let target = target.filter(|_| objective_impact.is_none());
            if target.is_none()
                && objective_impact.is_none()
                && !expired
                && let Some((_, _, hull)) = contact
                && let Some(round) = &mut self.assault
                && let Some(event) = map
                    .movers
                    .iter()
                    .find_map(|mover| mover.damage_event(hull, payload.damage))
            {
                round.emit(
                    self.time,
                    event,
                    self.fighters[bolt.owner].team == Some(round.attack_team),
                );
            }
            if target.is_none() && objective_impact.is_none() && !expired {
                if payload.kind.bio()
                    && let Some((point, normal, hull)) = contact
                {
                    let base = map
                        .movers
                        .iter()
                        .position(|mover| mover.collision_hull() == Some(hull));
                    let position = point + normal * 0.5;
                    let splashes = if payload.kind == ordnance::Kind::Glob {
                        let count = ordnance::bio_splash_count(payload.scale);
                        let base = art.scale.unwrap_or(2.0).max(0.01);
                        let original_scale = payload.scale;
                        payload.scale = original_scale.min(3.0 / base);
                        payload.damage =
                            (f32::from(payload.damage) * payload.scale / original_scale) as u16;
                        payload.blast = 75.0 * payload.scale * base;
                        count
                    } else {
                        0
                    };
                    bolt.position = position;
                    bolt.velocity = Vec3::default();
                    bolt.expires = self.time + ordnance::BIO_SURFACE_LIFETIME;
                    bolt.gel = Some(GelSurface {
                        normal,
                        landed: self.time,
                        splashes,
                        base: base.map(|index| (index, position - map.movers[index].offset)),
                    });
                    if let Some((texture, scale, lifetime)) = &art.scorch {
                        let point = map.collision.ray(point, normal * -8.0).unwrap_or(point);
                        if let Some(index) = base {
                            self.decals.project_mover(
                                &map.movers,
                                index,
                                point,
                                normal,
                                texture,
                                *scale,
                                self.time + lifetime,
                            );
                        } else {
                            self.decals.project(
                                &map.faces,
                                point,
                                normal,
                                texture,
                                *scale,
                                self.time + lifetime,
                            );
                        }
                    }
                    sounds.extend_at(
                        art.contact.iter().cloned(),
                        position,
                        CONTACT_SOUND_RADIUS,
                        1.0,
                    );
                    return true;
                }
                if let Some((contact, normal)) = wall {
                    if payload.rebounds > 0 {
                        payload.rebounds -= 1;
                        bolt.position = contact + normal * 0.7;
                        let retain = if chunk {
                            0.8
                        } else if payload.gravity > 0.0 {
                            0.64
                        } else {
                            0.95
                        };
                        bolt.velocity = ordnance::ricochet(bolt.velocity, normal, retain);
                        if chunk && bolt.velocity.dot(bolt.velocity) < 10_000.0 {
                            return false;
                        }
                        if !ricocheted {
                            sounds.extend_at(
                                art.contact.iter().cloned(),
                                contact,
                                CONTACT_SOUND_RADIUS,
                                1.0,
                            );
                        }
                        return true;
                    }
                } else {
                    bolt.position = end;
                    return true;
                }
            }
            let position = objective_impact.unwrap_or_else(|| {
                target.map_or(end, |(_, fraction)| {
                    bolt.position + (end - bolt.position) * fraction
                })
            }) - unit(bolt.velocity) * 0.5;
            if payload.blast > 0.0
                && !(payload.kind == ordnance::Kind::RazorAlt && target.is_some())
            {
                if payload.kind == ordnance::Kind::FlakShell
                    && target.is_none()
                    && !expired
                    && objective_impact.is_none()
                    && let Some((point, normal)) = wall
                {
                    let chunk = &map.ordnance[ordnance::Kind::Chunk as usize];
                    let scale = self.fighters[bolt.owner].amp_left(self.time) > 0.0;
                    let damage = (chunk.damage.unwrap_or(16.0) as u16).saturating_mul(if scale {
                        3
                    } else {
                        1
                    });
                    fragments.extend(ordnance::flak_fragments(normal).map(|direction| Bolt {
                        owner: bolt.owner,
                        position: point + normal * 0.5 + direction * 2.0,
                        velocity: direction * ordnance::Kind::Chunk.launch_speed(chunk, 0.5),
                        born: self.time,
                        expires: self.time + ordnance::FLAK_CHUNK_LIFETIME,
                        payload: ProjectilePayload {
                            kind: ordnance::Kind::Chunk,
                            damage,
                            blast: 0.0,
                            gravity: 0.0,
                            rebounds: ordnance::FLAK_CHUNK_REBOUNDS,
                            scale: 1.0,
                        },
                        pilot: None,
                        next_trail: self.time,
                        gel: None,
                        gel_trigger: None,
                        flight_audio: None,
                        seeking: None,
                    }));
                }
                let wave_offset = if payload.kind.warhead() {
                    let offset = if let Some((victim, _)) = target {
                        unit(position - self.fighters[victim].walker.position) * 16.0
                    } else if let Some((point, normal, hull)) = contact {
                        if let Some((texture, scale, duration)) = &art.scorch {
                            let mark = map.collision.ray(point, normal * -32.0).unwrap_or(point);
                            if let Some(index) = map
                                .movers
                                .iter()
                                .position(|mover| mover.collision_hull() == Some(hull))
                            {
                                self.decals.project_mover(
                                    &map.movers,
                                    index,
                                    mark,
                                    normal,
                                    texture,
                                    *scale,
                                    self.time + duration,
                                );
                            } else {
                                self.decals.project(
                                    &map.faces,
                                    mark,
                                    normal,
                                    texture,
                                    *scale,
                                    self.time + duration,
                                );
                            }
                        }
                        normal * 15.5
                    } else {
                        Vec3(0.0, 0.0, 16.0)
                    };
                    Some(offset)
                } else {
                    None
                };
                detonations.push(Detonation {
                    position,
                    owner: bolt.owner,
                    payload: *payload,
                    wave_offset,
                });
            } else if let Some((victim, _)) = target {
                let (damage, momentum) = ordnance::direct_damage(
                    payload.kind,
                    bolt.velocity,
                    position,
                    self.fighters[victim].walker.position,
                    payload.damage,
                    art.momentum.unwrap_or(10_000.0),
                );
                if damage == 0 {
                    return false;
                }
                if payload.kind == ordnance::Kind::RazorAlt {
                    self.traces.push(Trace {
                        start: position,
                        explosion: payload.kind,
                        born: self.time,
                        scale: 1.0,
                        expires: self.time + 0.7,
                        wave: None,
                    });
                }
                hits.push(Hit {
                    point: Some(position),
                    kind: if ordnance::projectile_headshot(
                        payload.kind,
                        position,
                        self.fighters[victim].walker.position,
                    ) {
                        HitKind::Headshot
                    } else if payload.kind.bio() {
                        HitKind::Corroded
                    } else {
                        HitKind::Impact
                    },
                    bypass_armor: false,
                    victim,
                    owner: Some(bolt.owner),
                    damage,
                    impulse: momentum * map.collision.profile.mass.max(1.0).recip(),
                });
            } else if wall.is_some() {
                sounds.extend_at(
                    art.contact.iter().chain(&art.sound).take(1).cloned(),
                    position,
                    CONTACT_SOUND_RADIUS,
                    0.9,
                );
            }
            false
        });
        self.detonate(map, detonations, hits, sounds);
        self.bolts.extend(fragments);
    }

    fn intercept_warheads(
        &mut self,
        map: &Map,
        dt: f32,
        hits: &mut Vec<Hit>,
        sounds: &mut SoundEvents,
    ) {
        let warheads: Vec<_> = self
            .bolts
            .iter()
            .enumerate()
            .filter(|(_, bolt)| bolt.payload.kind.warhead() && self.time < bolt.expires)
            .collect();
        if warheads.is_empty() {
            return;
        }
        let mut impacts = Vec::new();
        for (source_id, source) in self.bolts.iter().enumerate() {
            if source.payload.kind.warhead() || self.time >= source.expires || source.gel.is_some()
            {
                continue;
            }
            for &(target_id, target) in &warheads {
                if let Some(at) = ordnance::intercept_fraction(
                    map,
                    source.flight_segment(),
                    target.flight_segment(),
                    dt,
                ) && nearest_hit(
                    &self.fighters,
                    source.owner,
                    source.position,
                    source.velocity * (dt * at),
                    [0.0, 0.0],
                )
                .is_none()
                {
                    impacts.push((source_id, target_id, at));
                }
            }
        }
        if impacts.is_empty() {
            return;
        }
        impacts
            .sort_unstable_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
        let mut removed = vec![false; self.bolts.len()];
        let mut detonations = Vec::new();
        for (source, target, at) in impacts {
            if removed[source] || removed[target] {
                continue;
            }
            let owner = self.bolts[source].owner;
            for index in [source, target] {
                let bolt = &self.bolts[index];
                removed[index] = true;
                detonations.push(Detonation {
                    position: bolt.position + bolt.velocity * (dt * at),
                    owner,
                    payload: bolt.payload,
                    wave_offset: None,
                });
            }
        }
        let mut keep = removed.into_iter();
        self.bolts.retain(|_| !keep.next().unwrap());
        self.detonate(map, detonations, hits, sounds);
    }

    fn detonate(
        &mut self,
        map: &Map,
        mut queue: Vec<Detonation>,
        hits: &mut Vec<Hit>,
        sounds: &mut SoundEvents,
    ) {
        let mut next = 0;
        while next < queue.len() {
            let Detonation {
                position,
                owner,
                payload,
                wave_offset,
            } = queue[next];
            next += 1;
            let art = &map.ordnance[payload.kind as usize];
            let warhead = payload.kind.warhead();
            let wave_offset = wave_offset.filter(|_| warhead);
            let radius = if wave_offset.is_some() {
                ordnance::WARHEAD_INITIAL_RADIUS
            } else if warhead {
                ordnance::WARHEAD_INTERCEPT_RADIUS
            } else {
                payload.blast
            };
            let blast = if warhead {
                ordnance::warhead_blast(art, position, radius)
            } else {
                let momentum = art.momentum.unwrap_or(37_000.0)
                    * if payload.kind.bio() {
                        payload.scale * art.scale.unwrap_or(2.0)
                    } else {
                        1.0
                    };
                shock::Blast::radial(position, radius, f32::from(payload.damage), momentum)
            };
            let damage_scale = if self.fighters[owner].amp_left(self.time) > 0.0 {
                3u16
            } else {
                1
            };
            let damage_type = if payload.kind == ordnance::Kind::FlakShell {
                "FlakDeath"
            } else {
                art.damage_type.as_deref().unwrap_or("")
            };
            self.objective_blast(
                map,
                owner,
                &blast,
                if warhead { damage_scale } else { 1 },
                damage_type,
            );
            self.blast_translocators(map, owner, &blast, if warhead { damage_scale } else { 1 });
            for (victim, fighter) in self
                .fighters
                .iter()
                .enumerate()
                .filter(|(_, f)| f.health > 0 || (f.fell_at.is_some() && !f.gibbed))
            {
                if let Some((damage, momentum)) =
                    blast.hit_player(&map.collision, fighter.walker.position)
                {
                    hits.push(Hit {
                        point: None,
                        kind: if payload.kind.bio() {
                            HitKind::Corroded
                        } else {
                            HitKind::Impact
                        },
                        bypass_armor: false,
                        victim,
                        owner: Some(owner),
                        damage: damage.saturating_mul(if warhead { damage_scale } else { 1 }),
                        impulse: momentum * map.collision.profile.mass.max(1.0).recip(),
                    });
                }
            }
            let (duration, scale) = match payload.kind {
                _ if wave_offset.is_some() => (ordnance::WARHEAD_WAVE_LIFETIME, 2.8),
                _ if warhead => (1.0, 2.8),
                ordnance::Kind::FlakShell => ordnance::FLAK_SHELL_IMPACT,
                ordnance::Kind::Rocket | ordnance::Kind::Grenade => ordnance::ROCKET_IMPACT,
                kind if kind.bio() => (1.0, payload.scale * 1.4),
                _ => (0.48, payload.scale),
            };
            self.traces.push(Trace {
                start: position + wave_offset.unwrap_or_default(),
                explosion: payload.kind,
                born: self.time,
                scale,
                expires: self.time + duration,
                wave: wave_offset.map(|_| WarheadWave {
                    owner,
                    damage_scale,
                    struck: vec![false; self.fighters.len()],
                }),
            });
            sounds.extend_at(art.sound.iter().cloned(), position, BLAST_SOUND_RADIUS, 1.0);
            if warhead {
                sounds.extend_at(
                    art.contact.iter().cloned(),
                    position,
                    BLAST_SOUND_RADIUS,
                    1.0,
                );
            }
            self.bolts.retain_mut(|bolt| {
                let delta = bolt.position - position;
                if bolt.payload.blast > 0.0
                    && delta.dot(delta) < radius.powi(2)
                    && map.collision.ray(position, delta).is_none()
                {
                    if bolt.payload.kind.bio() {
                        bolt.trigger_gel(self.time);
                        return true;
                    }
                    queue.push(Detonation {
                        position: bolt.position,
                        owner,
                        payload: bolt.payload,
                        wave_offset: None,
                    });
                    false
                } else {
                    true
                }
            });
        }
    }

    fn advance_warhead_waves(
        &mut self,
        map: &Map,
        dt: f32,
        hits: &mut Vec<Hit>,
        sounds: &mut SoundEvents,
    ) {
        let mut intercepts = Vec::new();
        for trace in &mut self.traces {
            let Some(wave) = &mut trace.wave else {
                continue;
            };
            let phase_two = trace.born + ordnance::WARHEAD_PHASE_TWO;
            if self.time >= phase_two && self.time - dt < phase_two {
                let art = &map.ordnance[trace.explosion as usize];
                sounds.extend_at(
                    art.sound.iter().cloned(),
                    trace.start,
                    BLAST_SOUND_RADIUS,
                    1.0,
                );
            }
            let age = ((self.time - trace.born) * 10.0).floor() * 0.1;
            for (victim, fighter) in self.fighters.iter().enumerate() {
                if wave.struck[victim] || fighter.health == 0 || self.time < fighter.protected_until
                {
                    continue;
                }
                if let Some((damage, impulse)) =
                    ordnance::wave_hit(map, trace.start, fighter.walker.position, age)
                {
                    wave.struck[victim] = true;
                    if damage > 0 {
                        hits.push(Hit {
                            point: None,
                            kind: HitKind::Impact,
                            bypass_armor: false,
                            victim,
                            owner: Some(wave.owner),
                            damage: damage.saturating_mul(wave.damage_scale),
                            impulse,
                        });
                    }
                }
            }
            self.bolts.retain_mut(|bolt| {
                if !(bolt.payload.kind.bio() || bolt.payload.kind.warhead()) {
                    return true;
                }
                let Some((damage, _)) = ordnance::wave_hit(map, trace.start, bolt.position, age)
                else {
                    return true;
                };
                if damage <= 5 {
                    return true;
                }
                if bolt.payload.kind.bio() {
                    bolt.trigger_gel(self.time);
                    return true;
                }
                intercepts.push(Detonation {
                    position: bolt.position,
                    payload: bolt.payload,
                    owner: wave.owner,
                    wave_offset: None,
                });
                false
            });
        }
        self.detonate(map, intercepts, hits, sounds);
    }

    fn apply_hit(&mut self, map: &Map, hit: Hit, sounds: &mut SoundEvents) {
        self.apply_hit_from(map, hit, sounds, false);
    }

    fn apply_hit_from(&mut self, map: &Map, hit: Hit, sounds: &mut SoundEvents, cannon: bool) {
        if hit.victim == 0 && hit.damage != u16::MAX && self.cheats.protects() {
            return;
        }
        if (self.training_assault() || self.training_deathmatch() || self.training_ctf())
            && hit.victim == 0
            && hit.damage != u16::MAX
        {
            self.fighters[0].walker.add_velocity(hit.impulse);
            return;
        }
        if hit.owner.is_some_and(|owner| {
            owner != hit.victim && allied(self.fighters[owner].team, self.fighters[hit.victim].team)
        }) {
            let victim = &mut self.fighters[hit.victim];
            if victim.health > 0 {
                if hit.kind == HitKind::Hammer {
                    let mut impulse = hit.impulse;
                    if victim.walker.grounded {
                        impulse.2 = impulse.2.max(0.4 * impulse.dot(impulse).sqrt());
                    }
                    victim.walker.add_velocity(impulse);
                }
                if hit.damage > 0 {
                    self.say(map, hit.victim, radio::Call::FriendlyFire);
                }
            }
            return;
        }
        let victim = &mut self.fighters[hit.victim];
        if victim.health == 0 {
            let recent = victim.fell_at.is_some_and(|at| self.time - at > 0.0);
            if recent && !victim.gibbed && hit.damage != u16::MAX && hit.damage > 0 {
                let damage = if hit.kind == HitKind::Shot {
                    hit.damage * 2 / 5
                } else {
                    hit.damage
                };
                victim.corpse_damage = victim.corpse_damage.saturating_add(damage);
                if damage > 40 || (damage > 30 && victim.corpse_damage > 80) {
                    victim.walker.add_velocity(hit.impulse);
                    if let Some(chunks) =
                        spawn_body_gibs(map, victim, self.time, false, &mut self.gib_seed, sounds)
                    {
                        victim.gibbed = true;
                        self.body_gibs.push(chunks);
                    }
                }
            }
            return;
        }
        if hit.damage == 0
            || (hit.damage != u16::MAX
                && (hit.owner.is_some() || cannon)
                && self.time < victim.protected_until)
        {
            return;
        }
        let health_before = victim.health;
        let (damage, shield) = if hit.bypass_armor {
            (hit.damage, false)
        } else {
            super::absorb_damage(&mut victim.armor, hit.damage)
        };
        if shield {
            victim.shield_at = self.time;
            sounds.extend_at(
                map.powerups.shield_hit.iter().cloned(),
                victim.walker.position,
                CONTACT_SOUND_RADIUS,
                0.85,
            );
        }
        victim.health = victim.health.saturating_sub(damage);
        victim.walker.add_velocity(hit.impulse);
        if let Some(owner) = hit.owner.filter(|&owner| owner != hit.victim)
            && hit.impulse.dot(hit.impulse) > 0.0
        {
            victim.last_hostile_impulse = Some((owner, self.time));
        }
        if damage == 0 {
            return;
        }
        if hit.damage != u16::MAX {
            let kind = match hit.kind {
                HitKind::Corroded => FlashKind::Corroded,
                HitKind::Drowned => FlashKind::Drowned,
                _ => FlashKind::Damage,
            };
            if hit.victim == 0 {
                self.damage_flash.hit(damage, kind);
            }
            if (hit.owner.is_some() || cannon)
                && !matches!(hit.kind, HitKind::Corroded | HitKind::Drowned)
            {
                let center = victim.walker.position;
                let impulse = hit.impulse;
                let direction = if impulse.dot(impulse) > 0.001 {
                    unit(Vec3(
                        impulse.0,
                        impulse.1,
                        if impulse.2 > 0.0 {
                            impulse.2 * 0.5
                        } else {
                            impulse.2
                        },
                    ))
                } else {
                    Vec3(1.0, 0.0, 0.0)
                };
                let point = hit.point.unwrap_or(center - direction * PLAYER_RADIUS);
                let mut outward = unit(point - center);
                outward.2 *= 0.5;
                let origin = point + outward * (0.2 * PLAYER_RADIUS);
                let directional = matches!(hit.kind, HitKind::Shot | HitKind::Headshot);
                if directional
                    && self.show_decals
                    && !map.blood.splats.is_empty()
                    && let Some((wall, normal)) =
                        map.collision.ray_surface(origin, direction * 300.0)
                {
                    let index =
                        (self.time.to_bits() as usize ^ hit.victim) % map.blood.splats.len();
                    self.decals.project(
                        &map.faces,
                        wall,
                        normal,
                        &map.blood.splats[index],
                        map.blood.splat_scale,
                        self.time + map.blood.splat_lifetime,
                    );
                }
                self.blood_hits.push(BloodHit {
                    origin,
                    direction: if directional {
                        direction
                    } else {
                        Vec3(1.0, 0.0, 0.0)
                    },
                    born: self.time,
                });
            }
        }
        let since_pain = self.time - victim.hurt_at;
        victim.hurt_at = self.time;
        if victim.health > 0 {
            let needs_backup = self.rules.mode.team_based()
                && hit.owner.is_some_and(|owner| owner != hit.victim)
                && (victim.health < 35 || self.objectives.carries_flag(hit.victim));
            if since_pain > 0.37 {
                let slot = (usize::from(hit.damage) / 12).min(3);
                let sound = victim.actor_audio(map).pain[slot]
                    .as_ref()
                    .or(map.player_audio.pain[slot].as_ref());
                sounds.extend_at(
                    sound.cloned(),
                    victim.walker.position,
                    CONTACT_SOUND_RADIUS,
                    0.8,
                );
            }
            if needs_backup {
                self.say(map, hit.victim, radio::Call::Team(4, 15.0));
            }
            return;
        }
        victim.deaths += 1;
        victim.spree = 0;
        victim.decapitated = hit.kind == HitKind::Headshot;
        if hit.victim == 0 {
            self.player_frags = (0, f32::NEG_INFINITY);
        }
        self.drops
            .extend(DroppedWeapon::from_fighter(map, victim, self.time));
        victim.charge = None;
        victim.fell_at = Some(self.time);
        let overkill = damage.saturating_sub(health_before);
        let gibs = matches!(hit.kind, HitKind::Impact | HitKind::Hammer)
            && hit.damage != u16::MAX
            && (overkill > 80
                || (overkill > 40 && dm_training::gibs::roll(&mut self.gib_seed) < 0.6));
        if (gibs || victim.decapitated)
            && let Some(chunks) =
                spawn_body_gibs(map, victim, self.time, !gibs, &mut self.gib_seed, sounds)
        {
            victim.gibbed = gibs;
            self.body_gibs.push(chunks);
        }
        for bolt in &mut self.bolts {
            if bolt.owner == hit.victim {
                bolt.pilot = None;
            }
        }
        let deaths = &victim.actor_audio(map).death;
        let death = deaths[usize::from(victim.deaths - 1) % deaths.len()]
            .as_ref()
            .or_else(|| deaths.iter().flatten().next())
            .or_else(|| map.player_audio.death.iter().flatten().next());
        sounds.extend_at(
            death.cloned(),
            victim.walker.position,
            CONTACT_SOUND_RADIUS,
            1.0,
        );
        let owner = hit.owner.or_else(|| {
            victim
                .last_hostile_impulse
                .filter(|&(_, at)| self.time - at <= ENVIRONMENT_CREDIT_WINDOW)
                .map(|(owner, _)| owner)
        });
        self.report_frag(hit.victim, owner);
        if self.mode().team_based() {
            self.report_teammate_down(map, hit.victim);
        }
        if cannon {
            return;
        }
        if let Some(owner) = owner.filter(|&owner| owner != hit.victim) {
            let enemy = !allied(self.fighters[owner].team, self.fighters[hit.victim].team);
            let carrier_bonus = enemy && self.objectives.carries_flag(hit.victim);
            if enemy {
                let stats = &mut self.fighters[owner].stats;
                stats.kills = stats.kills.saturating_add(1);
                self.fighters[owner].spree = self.fighters[owner].spree.saturating_add(1);
                let spree = match self.fighters[owner].spree {
                    5 => Some((8, "Killing Spree!")),
                    10 => Some((9, "Rampage!")),
                    15 => Some((10, "Dominating!")),
                    20 => Some((11, "Unstoppable!")),
                    25 => Some((12, "Godlike!")),
                    _ => None,
                };
                if let Some((sample, text)) = spree {
                    self.announce(map, sample, text, sounds);
                }
            }
            self.fighters[owner].score = self.fighters[owner]
                .score
                .saturating_add(if carrier_bonus { 5 } else { 1 });
            if self.rules.mode == Mode::TeamDeathmatch
                && let Some(team) = self.fighters[owner].team
            {
                self.objectives.scores[team] = self.objectives.scores[team].saturating_add(1);
            }
            if !self.first_frag {
                self.first_frag = true;
                self.announce(map, 0, "First Blood!", sounds);
            }
            if enemy && owner != 0 {
                self.say(map, owner, radio::Call::Taunt);
            }
            if owner == 0 && enemy {
                if hit.kind == HitKind::Headshot {
                    self.announce(map, 5, "Head Shot!", sounds);
                }
                let (count, last) = self.player_frags;
                let count = if self.time - last <= 2.5 {
                    count.saturating_add(1)
                } else {
                    1
                };
                self.player_frags = (count, self.time);
                match count {
                    2 => self.announce(map, 1, "Double Kill!", sounds),
                    3 => self.announce(map, 2, "Multi Kill!", sounds),
                    4 => self.announce(map, 6, "Ultra Kill!", sounds),
                    5.. => self.announce(map, 7, "MONSTER KILL!", sounds),
                    _ => {}
                }
            }
        } else {
            self.fighters[hit.victim].score -= 1;
            if self.rules.mode == Mode::TeamDeathmatch
                && let Some(team) = self.fighters[hit.victim].team
            {
                self.objectives.scores[team] = self.objectives.scores[team].saturating_sub(1);
            }
        }
    }

    fn objective_target(
        &self,
        map: &Map,
        owner: usize,
        start: Vec3,
        delta: Vec3,
    ) -> Option<(f32, crate::assault::Target)> {
        if owner == 0
            && let Some((training, data)) = self.dm_training.as_ref().zip(map.dm_training.as_ref())
        {
            return training
                .trace(data, start, delta)
                .map(|(at, index)| (at, crate::assault::Target::Training(index)));
        }
        let (round, data) = self.assault.as_ref().zip(map.assault.as_ref())?;
        round.trace(
            data,
            start,
            delta,
            self.fighters[owner].team == Some(round.attack_team),
        )
    }

    fn damage_objective(
        &mut self,
        map: &Map,
        owner: usize,
        target: crate::assault::Target,
        damage: u16,
        damage_type: &str,
    ) {
        if let crate::assault::Target::Training(index) = target {
            if owner == 0
                && let Some((training, data)) =
                    self.dm_training.as_mut().zip(map.dm_training.as_ref())
            {
                let momentum =
                    self.fighters[owner].camera(map).look_direction() * (f32::from(damage) * 3.4);
                training.damage(data, index, damage, self.time, momentum, damage_type);
            }
            return;
        }
        if let Some((round, data)) = self.assault.as_mut().zip(map.assault.as_ref()) {
            let completed = round.completed();
            round.damage(
                data,
                target,
                damage,
                self.time,
                self.fighters[owner].team == Some(round.attack_team),
                damage_type,
            );
            if round.completed() > completed {
                self.say(map, owner, radio::Call::Team(16, 15.0));
            }
        }
    }

    fn objective_blast(
        &mut self,
        map: &Map,
        owner: usize,
        blast: &shock::Blast,
        scale: u16,
        damage_type: &str,
    ) {
        if owner == 0
            && let Some((training, data)) = self.dm_training.as_mut().zip(map.dm_training.as_ref())
        {
            let impacts: Vec<_> = training
                .targets(data)
                .filter_map(|(index, volume)| {
                    let (damage, impulse) =
                        blast.hit_actor(&map.collision, volume.position, volume.radius)?;
                    Some((index, damage.saturating_mul(scale), impulse))
                })
                .collect();
            for (index, damage, impulse) in impacts {
                training.damage(data, index, damage, self.time, impulse, damage_type);
            }
        }
        let Some((round, data)) = self.assault.as_mut().zip(map.assault.as_ref()) else {
            return;
        };
        let attacker = self.fighters[owner].team == Some(round.attack_team);
        for (index, fort) in data.forts.iter().enumerate() {
            if !fort.touch
                && round.active(index)
                && let Some((damage, _)) = blast.hit_player(&map.collision, fort.volume.position)
            {
                round.damage(
                    data,
                    crate::assault::Target::Fort(index),
                    damage.saturating_mul(scale),
                    self.time,
                    attacker,
                    damage_type,
                );
            }
        }
        for (index, trigger) in data.triggers.iter().enumerate() {
            if trigger.damage.is_some()
                && let Some((damage, _)) = blast.hit_player(&map.collision, trigger.volume.position)
            {
                round.damage(
                    data,
                    crate::assault::Target::Trigger(index),
                    damage.saturating_mul(scale),
                    self.time,
                    attacker,
                    damage_type,
                );
            }
        }
        for (index, turret) in data.turrets.iter().enumerate() {
            if let Some((damage, _)) = blast.hit_player(&map.collision, turret.volume.position) {
                round
                    .defenses
                    .damage(index, damage.saturating_mul(scale), self.time);
            }
        }
        for (index, charge) in data.effects.charges.iter().enumerate() {
            if round.environment.targetable(&data.effects, index)
                && blast
                    .hit_actor(&map.collision, charge.volume.position, charge.volume.radius)
                    .is_some()
            {
                round.environment.arm(&data.effects, index, self.time);
            }
        }
        for event in round
            .debris
            .blast(map, &data.effects, blast, damage_type, scale, self.time)
        {
            round.emit(self.time, event, attacker);
        }
    }

    fn bot_command(&mut self, map: &Map, id: usize, dt: f32) -> Command {
        let favorite = self
            .rated_roster
            .as_ref()
            .and_then(|roster| {
                id.checked_sub(1)
                    .and_then(|index| roster.favorites.get(index))
            })
            .copied()
            .flatten();
        let fighter = &self.fighters[id];
        if fighter.health == 0 {
            return Command::default();
        }
        if let Some(command) = follow_transfer(map, &mut self.fighters[id], self.time, dt) {
            return command;
        }
        let fighter = &self.fighters[id];
        let assault = self
            .assault
            .as_ref()
            .zip(map.assault.as_ref())
            .and_then(|(round, data)| {
                round
                    .destination(data, fighter.walker.position)
                    .map(|index| (&data.forts[index], fighter.team == Some(round.attack_team)))
            });
        let mut objective = assault
            .map(|(fort, attacking)| {
                if attacking && fort.touch {
                    fort.volume.position
                } else {
                    fort.destination
                }
            })
            .or_else(|| {
                let previous = fighter.bot.navigation_objective;
                if self.rules.mode == Mode::Domination
                    && let Some(team) = fighter.team
                    && let Some(point) = previous
                    && self
                        .objectives
                        .uncontrolled_points(team)
                        .any(|other| distance_squared(point, other) < 1.0)
                {
                    Some(point)
                } else {
                    self.objectives.destination(map, &self.fighters, id)
                }
            });
        let carrying_flag = self.objectives.carries_flag(id);
        let flag_span = map.flag_bases[0]
            .zip(map.flag_bases[1])
            .map_or(0.0, |(a, b)| distance_squared(a, b));
        let face_tactics = self.rules.mode == Mode::CaptureTheFlag && map.is_facing_worlds();
        let defending = face_tactics
            && self.objectives.flags_home()
            && fighter.team.is_some_and(|team| {
                let members = self
                    .fighters
                    .iter()
                    .skip(1)
                    .filter(|other| other.team == Some(team))
                    .count();
                members >= 3
                    && self
                        .fighters
                        .iter()
                        .enumerate()
                        .skip(1)
                        .find(|(_, other)| other.team == Some(team))
                        .is_some_and(|(index, _)| index == id)
            });
        if defending
            && let Some(team) = fighter.team
            && let Some(base) = map.flag_bases[team]
        {
            objective = Some(
                map.ctf_defense[team]
                    .iter()
                    .copied()
                    .min_by(|(a, ap), (b, bp)| {
                        bp.cmp(ap).then_with(|| {
                            distance_squared(*a, base).total_cmp(&distance_squared(*b, base))
                        })
                    })
                    .map_or(base, |(point, _)| point),
            );
        }
        let fighter = &mut self.fighters[id];
        let mut equipping = false;
        if (self.rules.mode == Mode::TeamDeathmatch
            || (face_tactics && !carrying_flag && self.objectives.flags_home()))
            && !Weapon::ALL.into_iter().any(|weapon| {
                weapon.switch_priority() > Weapon::Enforcer.switch_priority()
                    && fighter.inventory.usable(weapon)
            })
        {
            equipping = weapon_pickup_destination(&self.navigation, map, fighter, self.time)
                .is_some_and(|point| {
                    objective = Some(point);
                    true
                });
        } else {
            fighter.bot.gear_pickup = None;
        }
        let fighter = &self.fighters[id];
        if let Some((fort, true)) = assault
            && !fort.touch
        {
            let eye = fighter.camera(map);
            let delta = fort.volume.position - eye.position;
            if delta.dot(delta) < 650.0_f32.powi(2)
                && map.collision.ray(eye.position, delta).is_none()
            {
                let turn = self.rules.difficulty.combat().turn * dt;
                let (yaw, pitch) = aim_error(delta, fighter.yaw, fighter.pitch);
                let fallback = fighter
                    .inventory
                    .usable(Weapon::Enforcer)
                    .then_some(Weapon::Enforcer);
                if fallback.is_some() {
                    return Command {
                        look: [yaw.clamp(-turn, turn), pitch.clamp(-turn, turn)],
                        primary: yaw.abs() < 0.035 && pitch.abs() < 0.035,
                        preferred: fallback,
                        ..Command::default()
                    };
                }
            }
        }
        let skill = self.rules.difficulty.combat();
        let fighter = &self.fighters[id];
        if let Some(evading) = &fighter.bot.evasion
            && self.time < evading.until
        {
            return evade(fighter, evading.direction, dt);
        }
        if self.time >= fighter.bot.evade_again_at
            && let Some((direction, dodge)) = self.evade_direction(map, id, &skill)
        {
            let fighter = &mut self.fighters[id];
            let walk = direction * skill.evade_speed;
            fighter.bot.evasion = Some(Evasion {
                direction: walk,
                until: self.time + 0.3,
            });
            fighter.bot.evade_again_at = self.time + skill.evade_cooldown;
            let mut command = evade(fighter, walk, dt);
            if dodge {
                command.dodge = Some(movement_input(direction, fighter.yaw + command.look[0]));
            }
            return command;
        }
        let fighter = &self.fighters[id];
        let eye = fighter.camera(map);
        let enemy_carrier = fighter
            .team
            .and_then(|team| self.objectives.enemy_flag_carrier(team));
        let continuing = fighter.bot.target;
        let tracked_alive = continuing.is_some_and(|target| {
            self.fighters[target].health > 0 && !allied(fighter.team, self.fighters[target].team)
        });
        let attacker = fighter
            .last_hostile_impulse
            .filter(|&(_, at)| self.time - at < 0.7)
            .map(|(id, _)| id);
        let target = self
            .fighters
            .iter()
            .enumerate()
            .filter(|(other, fighter)| {
                *other != id
                    && fighter.health > 0
                    && self.time >= fighter.protected_until
                    && !allied(self.fighters[id].team, fighter.team)
            })
            .filter_map(|(other, fighter)| {
                let delta = fighter.walker.position + Vec3(0.0, 0.0, 12.0) - eye.position;
                let distance = delta.dot(delta);
                let known = continuing == Some(other) || attacker == Some(other);
                if !known
                    && distance > 180.0_f32.powi(2)
                    && delta.dot(eye.forward()) < 0.15 * delta.0.hypot(delta.1)
                {
                    return None;
                }
                if fighter.invis_left(self.time) > 0.0
                    && self.time - fighter.fired_at > 0.42
                    && distance > 145.0_f32.powi(2)
                {
                    return None;
                }
                (distance < 1450.0_f32.powi(2) && map.collision.ray(eye.position, delta).is_none())
                    .then_some((
                        other,
                        fighter.walker.position,
                        delta,
                        distance,
                        fighter.walker.velocity(),
                    ))
            })
            .min_by(|a, b| {
                let score = |id, distance| {
                    if Some(id) == enemy_carrier {
                        distance * 0.32
                    } else if Some(id) == continuing {
                        distance * 0.55
                    } else {
                        distance
                    }
                };
                f32::total_cmp(&score(a.0, a.3), &score(b.0, b.3))
            })
            .filter(|&(next, _, _, distance, _)| {
                !tracked_alive
                    || continuing == Some(next)
                    || enemy_carrier == Some(next)
                    || attacker == Some(next)
                    || fighter.bot.last_seen.is_none_or(|(point, at)| {
                        self.time - at >= 0.28
                            || distance < distance_squared(point, eye.position) * 0.44
                    })
            });
        let shock_combo = target.and_then(|(_, position, _, _, _)| {
            if self.rules.difficulty != Difficulty::Hard
                || fighter.weapon != Weapon::Shock
                || fighter.inventory.ammo(Weapon::Shock) < 3
                || self.time < fighter.ready_at
            {
                return None;
            }
            let art = shock::assets(map)?;
            let origin = art.beam_origin(&eye);
            self.shock
                .incoming(art.speed)
                .filter(|(owner, _, _, _, _)| *owner == id)
                .filter_map(|(_, ball, velocity, _, _)| {
                    let ball = ball + velocity * dt;
                    let distance = distance_squared(position, ball);
                    let ray = ball - origin;
                    (distance < 145.0_f32.powi(2)
                        && ray.dot(ray) > 265.0_f32.powi(2)
                        && map.collision.ray(origin, ray).is_none()
                        && map.collision.ray(ball, position - ball).is_none())
                    .then_some((ray, distance))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(ray, _)| ray)
        });
        let approach_fort = assault.is_some_and(|(fort, attacking)| {
            attacking
                && !fort.touch
                && distance_squared(fort.destination, fort.volume.position) > 1.0
                && self
                    .assault
                    .as_ref()
                    .is_some_and(|round| round.completed() > 0)
        });
        // On a long return route, avoid letting a distant skirmish delay the intercept.
        let chase_distance: f32 = if flag_span > 7_168.0_f32.powi(2) {
            300.0
        } else {
            450.0
        };
        let pursuit = enemy_carrier.is_some()
            && target.is_some_and(|(opponent, _, _, distance, _)| {
                Some(opponent) != enemy_carrier && distance > chase_distance.powi(2)
            });
        let keep_route = carrying_flag
            || pursuit
            || assault.is_some_and(|(fort, attacking)| attacking && fort.touch)
            || approach_fort
            || (face_tactics
                && !defending
                && fighter.bot.goal.and_then(Step::movement_goal).is_some()
                && target.is_some_and(|(_, _, _, range, _)| range > 580.0_f32.powi(2)))
            || (equipping
                && (self.rules.mode == Mode::TeamDeathmatch
                    || target.is_some_and(|(_, _, _, range, _)| range > 300.0_f32.powi(2))))
            || (self.rules.mode == Mode::CaptureTheFlag
                && fighter.bot.goal.and_then(Step::movement_goal).is_some()
                && target.is_some_and(|(opponent, point, _, distance, _)| {
                    // Pass a distant opponent when a teammate is already fighting them.
                    distance > 520.0_f32.powi(2)
                        && self.fighters.iter().enumerate().any(|(other, ally)| {
                            other != id
                                && ally.health > 0
                                && allied(fighter.team, ally.team)
                                && ally.bot.target == Some(opponent)
                                && ally
                                    .bot
                                    .last_seen
                                    .is_some_and(|(_, at)| self.time - at < 0.25)
                                && distance_squared(ally.walker.position, point) < 400.0_f32.powi(2)
                        })
                }));
        let fighter = &mut self.fighters[id];
        let regroup = assault.is_some_and(|(_, attacking)| attacking) && target.is_none();
        let seek_health = if face_tactics {
            target.is_some_and(|(_, _, _, range, _)| range > 325.0_f32.powi(2))
        } else {
            target.is_some() || regroup
        };
        if (!keep_route || regroup)
            && let Some(command) = try_retreat(
                &self.navigation,
                map,
                fighter,
                &skill,
                seek_health,
                face_tactics,
                self.time,
                dt,
            )
        {
            return command;
        }
        let bot = &mut fighter.bot;
        let mut covering_fire = None;
        if let Some((other, target_position, delta, distance, velocity)) = target {
            let reacquired = bot.target == Some(other)
                && bot
                    .hidden_since
                    .is_some_and(|since| self.time - since > 0.12);
            bot.hidden_since = None;
            bot.last_seen = Some((target_position, self.time));
            if !keep_route {
                bot.plan_origin = None;
            }
            if bot.target != Some(other) || reacquired {
                bot.target = Some(other);
                bot.react_at = self.time + skill.reaction + (id % 3) as f32 * 0.07;
                bot.weapon_mode = None;
                bot.observation = None;
                bot.maneuver = None;
            }
            let observed =
                bot.observation
                    .get_or_insert((eye.position + delta, velocity, self.time));
            if self.time - observed.2 >= skill.tracking_interval {
                *observed = (eye.position + delta, velocity, self.time);
            }
            let (observed_position, velocity, sampled_at) = *observed;
            let mut delta = observed_position - eye.position
                + velocity * ((self.time - sampled_at) * skill.lead * 0.55);
            let range = distance.sqrt();
            let charge = fighter.charge;
            let weapon = if shock_combo.is_some()
                || charge.is_some()
                || (self.time - fighter.selected_at < 1.1
                    && fighter.inventory.usable(fighter.weapon))
            {
                fighter.weapon
            } else {
                fighter.inventory.preferred_with_favorite(range, favorite)
            };
            let (alt, shot) = if shock_combo.is_some() {
                (false, arsenal::shot(Weapon::Shock, false))
            } else {
                charge.map_or_else(
                    || {
                        let ammo = fighter.inventory.ammo(weapon);
                        if let Some((chosen, alt, until)) = bot.weapon_mode
                            && chosen == weapon
                            && self.time < until
                            && ammo >= arsenal::shot(weapon, alt).ammo
                        {
                            return (alt, arsenal::shot(weapon, alt));
                        }
                        let result = arsenal::bot_shot(weapon, ammo, range);
                        bot.weapon_mode = Some((weapon, result.0, self.time + 0.55));
                        result
                    },
                    |charge| (charge.alternate, arsenal::shot(weapon, charge.alternate)),
                )
            };
            let mut clear = true;
            let attack_range = match shot.path {
                Path::Missile {
                    kind,
                    blast,
                    gravity,
                    ..
                } => {
                    let speed = arsenal::velocity(map, kind);
                    let lead = ai::intercept(delta, velocity, speed);
                    let travel = lead.dot(lead).sqrt() / speed;
                    let fall = -map.collision.regions.at(eye.position).gravity.2;
                    let launch_lift = kind
                        .launch_velocity(&map.ordnance[kind as usize], Vec3::default(), 0.5)
                        .2;
                    let lift = 0.5 * gravity * fall * travel * travel - launch_lift * travel;
                    let aim = delta + (lead - delta) * skill.lead + Vec3(0.0, 0.0, lift);
                    clear = range > blast * 1.08;
                    if map.collision.ray(eye.position, aim).is_none() {
                        delta = aim;
                    }
                    if kind == ordnance::Kind::Chunk {
                        1100.0
                    } else {
                        speed * if gravity > 0.0 { 0.95 } else { 1.45 }
                    }
                }
                Path::Trace { range, .. } => range,
                Path::Shock if alt => {
                    let speed = shock::assets(map).map_or(1000.0, |assets| assets.speed);
                    let aim = delta + (ai::intercept(delta, velocity, speed) - delta) * skill.lead;
                    clear = range > 90.0;
                    if map.collision.ray(eye.position, aim).is_none() {
                        delta = aim;
                    }
                    speed * 1.45
                }
                Path::Shock => 10_000.0,
                Path::Zoom => 0.0,
            };
            let step = || {
                let [side, pace] = ai::shot_bias(id, (self.time * 9.0) as u32);
                let direction = if side.abs() < 0.24 {
                    0.0
                } else {
                    side.signum()
                };
                (direction, self.time + 1.1 + (pace + 1.0) * 0.8)
            };
            let maneuver = bot.maneuver.get_or_insert_with(step);
            if self.time >= maneuver.1 {
                *maneuver = step();
            }
            let error = range.max(370.0) * skill.error;
            let desired_bias = ai::shot_bias(id, fighter.fired_count);
            let bias = bot.aim_bias.get_or_insert(desired_bias);
            for (axis, desired) in bias.iter_mut().zip(desired_bias) {
                *axis += (desired - *axis) * (1.0 - (-12.0 * dt).exp());
            }
            let [side_error, height_error] = *bias;
            delta = shock_combo.unwrap_or(
                delta
                    + eye.right() * (side_error * error)
                    + Vec3(0.0, 0.0, height_error * error * 0.55),
            );
            let (turn, pitch) = aim_error(delta, fighter.yaw, fighter.pitch);
            let yaw = turn.clamp(-skill.turn * dt, skill.turn * dt);
            let tilt = pitch.clamp(-skill.turn * dt * 0.75, skill.turn * dt * 0.75);
            let firing = self.time >= bot.react_at
                && (turn - yaw).abs() < 0.045
                && (pitch - tilt).abs() < 0.045
                && range < attack_range
                && clear;
            let release_charge = firing
                && charge.is_some_and(|charge| {
                    let wanted = match self.rules.difficulty {
                        Difficulty::Easy => 1,
                        Difficulty::Standard => 2,
                        Difficulty::Hard => 3,
                    };
                    let rocket = map.arsenal.get(&weapon).and_then(|art| art.rocket.as_ref());
                    self.time - charge.since >= charge.profile.time_for(rocket, wanted).max(0.12)
                });
            let hold_trigger = firing && !release_charge && fighter.charge_locked != Some(alt);
            let advance = if weapon == Weapon::Hammer {
                ((range - 49.0) / 120.0).clamp(0.0, 0.85)
            } else {
                ((range - (attack_range * 0.58).min(360.0)) / 450.0).clamp(-0.28, 0.65)
            };
            let offset = target_position - fighter.walker.position;
            let forward = unit(Vec3(offset.0, offset.1, 0.0));
            let right = Vec3(-forward.1, forward.0, 0.0);
            let desired = forward * advance + right * (maneuver.0 * skill.strafe);
            bot.combat_move =
                bot.combat_move + (desired - bot.combat_move) * (1.0 - (-5.0 * dt).exp());
            let movement = safe_combat_move(map, &fighter.walker, bot.combat_move);
            let combat = Command {
                movement: movement_input(movement, fighter.yaw + yaw),
                look: [yaw, tilt],
                primary: hold_trigger && !alt,
                alternate: hold_trigger && alt,
                release_charge,
                preferred: (weapon != fighter.weapon).then_some(weapon),
                ..Command::default()
            };
            if !keep_route {
                return combat;
            }
            covering_fire = Some(combat);
        }
        if !keep_route
            && let Some((point, seen)) = bot.last_seen
            && tracked_alive
            && self.time - seen < 0.28
        {
            bot.hidden_since.get_or_insert(self.time);
            let (turn, pitch) = aim_error(point - eye.position, fighter.yaw, fighter.pitch);
            let yaw = turn.clamp(-skill.turn * dt, skill.turn * dt);
            bot.combat_move = bot.combat_move * (-7.0 * dt).exp();
            let movement = safe_combat_move(map, &fighter.walker, bot.combat_move);
            return Command {
                movement: movement_input(movement, fighter.yaw + yaw),
                look: [yaw, pitch.clamp(-skill.turn * dt, skill.turn * dt)],
                ..Command::default()
            };
        }
        if covering_fire.is_none() && bot.target.take().is_some() {
            bot.goal = None;
            bot.rethink_at = self.time;
            bot.hidden_since = None;
        }
        if defending
            && !equipping
            && target.is_none()
            && objective.is_some_and(|point| {
                distance_squared(point, fighter.walker.position) < 78.0_f32.powi(2)
            })
        {
            bot.goal = None;
            let yaw = fighter
                .team
                .and_then(|team| map.flag_bases[1 - team])
                .map_or(0.0, |base| {
                    aim_error(base - fighter.walker.position, fighter.yaw, fighter.pitch).0
                });
            return Command {
                look: [
                    yaw.clamp(-skill.turn * dt, skill.turn * dt),
                    -fighter.pitch * dt,
                ],
                ..Command::default()
            };
        }
        bot.combat_move = Vec3::default();
        let position = fighter.walker.position;
        let check_progress = self.time >= bot.rethink_at;
        let movement_goal = bot.goal.and_then(Step::movement_goal);
        let arrived = match bot.goal {
            Some(Step::Walk(point)) => near_waypoint(point, position),
            Some(Step::Swim(point)) => distance_squared(point, position) < WAYPOINT_RADIUS.powi(2),
            _ => false,
        };
        let stalled = check_progress
            && !arrived
            && bot.plan_origin.is_some_and(|origin| {
                movement_goal.is_some_and(|goal| {
                    distance_squared(origin, goal).sqrt() - distance_squared(position, goal).sqrt()
                        < 18.0
                })
            });
        let objective_changed = match (bot.navigation_objective, objective) {
            (Some(previous), Some(next)) => distance_squared(previous, next) > 125.0_f32.powi(2),
            (None, None) => false,
            _ => true,
        };
        if objective_changed {
            bot.last_waypoint = None;
            bot.wall_detour.clear();
        }
        if stalled && let Some(point) = movement_goal {
            if fighter.walker.grounded
                && let Some(mut route) =
                    navigation::walk_around_wall(&map.collision, position, point)
            {
                route.reverse();
                bot.wall_detour = route;
                bot.rethink_at = self.time + 3.0;
                return follow_transfer(map, fighter, self.time, dt).unwrap_or_default();
            }
            if fighter.walker.grounded
                && self.time >= bot.route_jump_again_at
                && let Some(jump) = navigation::Jump::probe(&map.collision, position, point)
            {
                bot.goal = Some(Step::Jump(jump));
                bot.route_jump_again_at = self.time + 4.0;
                return follow_transfer(map, fighter, self.time, dt).unwrap_or_default();
            }
            bot.avoid_waypoint(point, self.time + 18.0);
        }
        if arrived
            && let Some(point) = movement_goal
            && bot
                .last_waypoint
                .is_none_or(|last| distance_squared(last, point) > 32.0_f32.powi(2))
        {
            if let Some(last) = bot.last_waypoint.replace(point) {
                bot.avoid_waypoint(last, self.time + 2.5);
            }
        }
        if arrived || stalled || objective_changed || (check_progress && bot.goal.is_none()) {
            bot.plan_origin = Some(position);
            bot.navigation_objective = objective;
            bot.blocked_waypoints
                .retain(|&(_, until)| self.time < until);
            let blocked = &bot.blocked_waypoints;
            let control_route = (self.rules.mode == Mode::Domination)
                .then_some(fighter.team)
                .flatten()
                .and_then(|team| {
                    self.objectives
                        .uncontrolled_points(team)
                        .filter_map(|point| {
                            let (step, cost) = self.navigation.route_avoiding(
                                &map.collision,
                                position,
                                point,
                                blocked,
                            )?;
                            Some((point, step, cost))
                        })
                        .min_by(|a, b| a.2.total_cmp(&b.2))
                });
            let objective_step = if let Some((point, step, _)) = control_route {
                bot.navigation_objective = Some(point);
                Some(step)
            } else {
                objective
                    .and_then(|point| {
                        let continuation =
                            if arrived && !objective_changed && (approach_fort || equipping) {
                                self.navigation.continue_from_waypoint(
                                    &map.collision,
                                    movement_goal?,
                                    point,
                                    blocked,
                                )
                            } else {
                                None
                            };
                        continuation
                            .or_else(|| {
                                self.navigation.next_step_avoiding(
                                    &map.collision,
                                    position,
                                    point,
                                    blocked,
                                )
                            })
                            .or_else(|| {
                                if !face_tactics {
                                    if !carrying_flag {
                                        return None;
                                    }
                                    let floor =
                                        self.objectives.flag_base_floor(fighter.team?, point)?;
                                    return self.navigation.next_step_avoiding(
                                        &map.collision,
                                        position,
                                        floor,
                                        blocked,
                                    );
                                }
                                self.objectives
                                    .flag_approaches(map, point)
                                    .filter_map(|approach| {
                                        self.navigation.route_avoiding(
                                            &map.collision,
                                            position,
                                            approach,
                                            blocked,
                                        )
                                    })
                                    .min_by(|a, b| a.1.total_cmp(&b.1))
                                    .map(|(step, _)| step)
                            })
                    })
                    .or_else(|| {
                        assault.and_then(|(fort, attacking)| {
                            (attacking
                                && fort.touch
                                && distance_squared(fort.destination, fort.volume.position) > 1.0)
                                .then(|| {
                                    self.navigation.next_step_avoiding(
                                        &map.collision,
                                        position,
                                        fort.destination,
                                        blocked,
                                    )
                                })
                                .flatten()
                        })
                    })
            };
            bot.goal = objective_step.or_else(|| {
                let team_deathmatch = self.rules.mode == Mode::TeamDeathmatch;
                let stocked = fighter
                    .inventory
                    .preferred_with_favorite(560.0, favorite)
                    .switch_priority()
                    > Weapon::Enforcer.switch_priority();
                let mut supplies: Vec<_> = map
                    .props
                    .iter()
                    .filter(|prop| {
                        prop.visible
                            && !near_waypoint(prop.position, position)
                            && match prop.item {
                                Some(Item::Health(_, max)) => fighter.health < max.min(80),
                                Some(Item::Armor(kind)) => {
                                    fighter.armor[kind as usize]
                                        < kind.pickup_charge(&fighter.armor)
                                }
                                Some(Item::Power(power, charge)) => {
                                    fighter.power.wants(power, charge, self.time)
                                }
                                Some(Item::Gun(weapon)) => !fighter.inventory.owns(weapon),
                                Some(Item::Ammo(weapon, _)) => {
                                    fighter.inventory.owns(weapon)
                                        && fighter.inventory.ammo(weapon)
                                            < super::max_ammo(&map.arsenal, weapon) / 3
                                }
                                _ => false,
                            }
                    })
                    .map(|prop| {
                        let distance = distance_squared(prop.position, position);
                        let cost = if team_deathmatch
                            && stocked
                            && matches!(prop.item, Some(Item::Armor(_)))
                        {
                            distance * 0.3
                        } else {
                            distance
                        };
                        (prop.position, cost)
                    })
                    .collect();
                supplies.sort_by(|a, b| a.1.total_cmp(&b.1));
                let chase = bot
                    .last_seen
                    .filter(|&(point, time)| {
                        self.time - time < 3.0
                            && distance_squared(point, position) > 90.0_f32.powi(2)
                    })
                    .map(|(point, _)| point);
                let route = |point| {
                    self.navigation
                        .next_step_avoiding(&map.collision, position, point, blocked)
                };
                let supply = || supplies.into_iter().find_map(|(point, _)| route(point));
                let pursue = || chase.and_then(route);
                if stocked && !team_deathmatch {
                    pursue().or_else(supply)
                } else {
                    supply().or_else(pursue)
                }
            });
            if bot.goal.is_none() {
                bot.goal = navigation::swim_to_surface(&map.collision, position, blocked);
            }
            if bot.goal.is_none() {
                bot.goal = self
                    .navigation
                    .recovery(&map.collision, position, objective, blocked);
            }
            if bot.goal.is_none() {
                bot.goal = (0..12).find_map(|offset| {
                    let yaw = fighter.yaw
                        + (offset as f32 + id as f32 + self.time.floor()) * std::f32::consts::TAU
                            / 12.0;
                    let direction = Vec3(yaw.cos(), yaw.sin(), 0.0);
                    [280.0, 140.0].into_iter().find_map(|distance| {
                        let point = position + direction * distance;
                        navigation::walk_link(&map.collision, position, point)
                            .then_some(Step::Walk(point))
                    })
                });
            }
            bot.rethink_at = self.time + 1.35;
        } else if check_progress {
            bot.plan_origin = Some(position);
            bot.rethink_at = self.time + 1.35;
        }
        if let Some(command) = follow_transfer(map, fighter, self.time, dt) {
            return command;
        }
        if let Some(goal) = fighter.bot.goal.and_then(Step::movement_goal)
            && map.collision.regions.at(position).water
        {
            let delta = goal - position;
            let (yaw, pitch) = aim_error(delta, fighter.yaw, fighter.pitch);
            let turn = 4.6 * dt;
            let steer_yaw = yaw.clamp(-turn, turn);
            let steer_pitch = pitch.clamp(-turn, turn);
            return Command {
                look: [steer_yaw, steer_pitch],
                movement: [0.8 * (yaw - steer_yaw).cos().max(0.0), 0.0],
                jump: delta.2 > 18.0 && delta.0.hypot(delta.1) < 120.0,
                normal_jump: true,
                ..Command::default()
            };
        }
        if let Some(goal) = fighter.bot.goal.and_then(Step::movement_goal) {
            let mut route = steer(fighter, goal, dt);
            let distant_bases = flag_span > 8_192.0_f32.powi(2);
            if carrying_flag
                && (face_tactics || distant_bases)
                && distance_squared(position, goal) > 160.0_f32.powi(2)
            {
                route.movement = route.movement.map(|axis| axis * 1.25);
            }
            if let Some(mut fire) = covering_fire {
                let [forward, strafe] = route.movement;
                let (sin, cos) = (fighter.yaw + route.look[0]).sin_cos();
                let direction = Vec3(
                    cos * forward - sin * strafe,
                    sin * forward + cos * strafe,
                    0.0,
                );
                fire.movement = movement_input(direction, fighter.yaw + fire.look[0]);
                return fire;
            }
            return route;
        }
        if fighter
            .airborne_since
            .is_some_and(|since| self.time - since >= 2.0)
            && fighter.walker.speed() < 15.0
            && let Some(downhill) = navigation::steep_descent(&map.collision, position)
        {
            // A steep face cannot become a walkable floor. Use air control to clear it.
            return drive(fighter, downhill * 0.65, dt);
        }
        if self.rules.mode.team_based() {
            if let Some(fire) = covering_fire {
                return fire;
            }
            let limit = 1.8 * dt;
            let turn = objective.map_or(0.0, |point| {
                aim_error(point - position, fighter.yaw, fighter.pitch)
                    .0
                    .clamp(-limit, limit)
            });
            return Command {
                look: [turn, -fighter.pitch * (dt * 4.0).min(1.0)],
                ..Command::default()
            };
        }
        Command {
            look: [(1.8 * dt).min(1.5), -fighter.pitch * (dt * 4.0).min(1.0)],
            ..Command::default()
        }
    }

    fn evade_direction(&self, map: &Map, id: usize, skill: &ai::Combat) -> Option<(Vec3, bool)> {
        let fighter = &self.fighters[id];
        let position = fighter.walker.position;
        if !fighter.walker.grounded || map.collision.regions.at(position).water {
            return None;
        }
        let eye = fighter.camera(map);
        let threat = self
            .bolts
            .iter()
            .map(|bolt| {
                (
                    bolt.owner,
                    bolt.position,
                    bolt.velocity,
                    bolt.born,
                    bolt.payload.blast,
                )
            })
            .chain(
                self.shock
                    .incoming(shock::assets(map).map_or(1000.0, |assets| assets.speed)),
            )
            .filter_map(|(owner, location, velocity, born, blast)| {
                if owner == id
                    || self
                        .fighters
                        .get(owner)
                        .is_some_and(|other| allied(fighter.team, other.team))
                    || self.time - born < skill.reaction.min(0.28)
                {
                    return None;
                }
                let relative = velocity - fighter.walker.velocity();
                let speed_squared = relative.dot(relative);
                if speed_squared < 100.0 {
                    return None;
                }
                let offset = location - position;
                let visible = location - eye.position;
                if visible.dot(eye.forward()) <= 0.12 * visible.0.hypot(visible.1) {
                    return None;
                }
                let closest = -offset.dot(relative) / speed_squared;
                if !(0.02..=skill.evade_window).contains(&closest) {
                    return None;
                }
                let pass = offset + relative * closest;
                let clearance = 27.0 + blast.min(120.0) * 0.3;
                if pass.dot(pass) >= clearance * clearance
                    || map.collision.ray(eye.position, visible).is_some()
                    || map.collision.ray(location, velocity * closest).is_some()
                {
                    return None;
                }
                let side = unit(Vec3(-relative.1, relative.0, 0.0));
                (side.dot(side) > 0.5).then_some((closest, pass, side, blast >= 100.0))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let mortar = self.assault.as_ref().and_then(|round| {
            round.environment.threatened_by_mortar(
                map,
                fighter,
                self.time,
                skill.reaction,
                skill.evade_window * 3.0,
            )
        });
        let threat = threat
            .into_iter()
            .chain(mortar)
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        let (_, pass, side, explosive) = threat;
        let dodge = skill.dodge && explosive;
        let intent = fighter.bot.combat_move;
        [side, side * -1.0]
            .into_iter()
            .filter(|&direction| {
                let step = direction * if dodge { 160.0 } else { 65.0 };
                if map
                    .collision
                    .projectile_surface(position, step, PLAYER_RADIUS, PLAYER_HEIGHT)
                    .is_some()
                {
                    return false;
                }
                // Probe both the middle and the end of the escape so the bot
                // doesn't dodge across a hole toward an otherwise safe platform.
                [0.5, 1.0].into_iter().all(|offset| {
                    let point = position + step * offset;
                    let ground = map.collision.ray(point, Vec3(0.0, 0.0, -75.0));
                    let zone = map.collision.regions.at(point);
                    ground.is_some() && !zone.water && !zone.pain
                })
            })
            .min_by(|a, b| {
                a.dot(pass - intent * 24.0)
                    .total_cmp(&b.dot(pass - intent * 24.0))
            })
            .map(|direction| (direction, dodge))
    }
}

fn weapon_pickup_destination(
    navigation: &Navigation,
    map: &Map,
    fighter: &mut Fighter,
    time: f32,
) -> Option<Vec3> {
    let position = fighter.walker.position;
    let bot = &mut fighter.bot;
    if let Some(index) = bot.gear_pickup {
        let prop = &map.props[index];
        if prop.visible
            && time < bot.gear_check_at
            && !bot.blocked_waypoints.iter().any(|&(blocked, until)| {
                time < until && distance_squared(blocked, prop.position) < 40.0_f32.powi(2)
            })
        {
            return Some(prop.position);
        }
        bot.gear_pickup = None;
        bot.gear_check_at = time;
    }
    if time < bot.gear_check_at {
        return None;
    }
    bot.blocked_waypoints.retain(|&(_, until)| time < until);
    let mut pickups = map
        .props
        .iter()
        .enumerate()
        .filter_map(|(index, prop)| {
            let Some(Item::Gun(weapon)) = prop.item else {
                return None;
            };
            let distance = distance_squared(prop.position, position);
            (prop.visible
                && weapon.switch_priority() > Weapon::Enforcer.switch_priority()
                && !fighter.inventory.usable(weapon)
                && distance < 1350.0_f32.powi(2))
            .then_some((index, distance))
        })
        .collect::<Vec<_>>();
    pickups.sort_by(|a, b| a.1.total_cmp(&b.1));
    let choice = pickups
        .into_iter()
        .take(5)
        .filter_map(|(index, _)| {
            let (_, cost) = navigation.route_avoiding(
                &map.collision,
                position,
                map.props[index].position,
                &bot.blocked_waypoints,
            )?;
            (cost < 1550.0).then_some((index, cost))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    bot.gear_pickup = choice.map(|(index, _)| index);
    bot.gear_check_at = time + if choice.is_some() { 4.0 } else { 1.25 };
    Some(map.props[bot.gear_pickup?].position)
}

fn try_retreat(
    navigation: &Navigation,
    map: &Map,
    fighter: &mut Fighter,
    skill: &ai::Combat,
    under_fire: bool,
    local_detour: bool,
    time: f32,
    dt: f32,
) -> Option<Command> {
    if fighter.bot.retreat.as_ref().is_some_and(|plan| {
        time >= plan.until || !map.props[plan.pickup].visible || fighter.health >= 63
    }) {
        fighter.bot.retreat = None;
        fighter.bot.goal = None;
        fighter.bot.rethink_at = time;
        fighter.bot.retreat_retry_at = time + 1.0;
    }
    let position = fighter.walker.position;
    let reach: f32 = if local_detour { 540.0 } else { 1750.0 };
    if fighter.bot.retreat.is_none()
        && under_fire
        && fighter.health <= skill.rush_health
        && time >= fighter.bot.retreat_retry_at
    {
        fighter.bot.retreat_retry_at = time + 1.1;
        let mut supplies: Vec<_> = map
            .props
            .iter()
            .enumerate()
            .filter(|(_, prop)| {
                prop.visible
                    && matches!(prop.item, Some(Item::Health(_, cap)) if cap > fighter.health)
            })
            .map(|(id, prop)| (id, distance_squared(prop.position, position)))
            .filter(|(_, distance)| *distance < reach.powi(2))
            .collect();
        supplies.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        if let Some((pickup, step)) = supplies.into_iter().take(3).find_map(|(id, _)| {
            let (step, cost) =
                navigation.route_avoiding(&map.collision, position, map.props[id].position, &[])?;
            (!local_detour || cost < reach).then_some((id, step))
        }) {
            fighter.bot.retreat = Some(Retreat {
                pickup,
                until: time + if local_detour { 3.0 } else { 9.0 },
            });
            fighter.bot.rethink_at = time + 1.0;
            fighter.bot.goal = Some(step);
            fighter.bot.target = None;
        }
    }
    let pickup = fighter.bot.retreat.as_ref()?.pickup;
    if time >= fighter.bot.rethink_at
        || fighter
            .bot
            .goal
            .is_none_or(|goal| matches!(goal, Step::Walk(point) if near_waypoint(point, position)))
    {
        fighter.bot.goal =
            navigation.next_step(&map.collision, position, map.props[pickup].position);
        fighter.bot.rethink_at = time + 1.0;
        if fighter.bot.goal.is_none() {
            fighter.bot.retreat = None;
            fighter.bot.retreat_retry_at = time + 1.0;
            return None;
        }
    }
    follow_transfer(map, fighter, time, dt).or_else(|| {
        let Step::Walk(point) = fighter.bot.goal? else {
            return None;
        };
        Some(steer(fighter, point, dt))
    })
}

fn follow_transfer(map: &Map, fighter: &mut Fighter, time: f32, dt: f32) -> Option<Command> {
    if let Some(&point) = fighter.bot.wall_detour.last() {
        if time < fighter.bot.rethink_at {
            let offset = point - fighter.walker.position;
            // Advance only after taking the corner, or a short segment cuts back into the wall.
            let next = if offset.0.hypot(offset.1) < 12.0 && offset.2.abs() < 56.0 {
                fighter.bot.wall_detour.pop();
                fighter.bot.rethink_at = time + 3.0;
                fighter.bot.wall_detour.last().copied()
            } else {
                Some(point)
            };
            if let Some(next) = next {
                return Some(steer(fighter, next, dt));
            }
        } else {
            fighter
                .bot
                .avoid_waypoint(fighter.bot.wall_detour[0], time + 18.0);
            fighter.bot.wall_detour.clear();
        }
        fighter.bot.goal = None;
        fighter.bot.rethink_at = time;
    }
    if fighter.bot.lift.is_none() {
        match fighter.bot.goal? {
            Step::Walk(_) | Step::Swim(_) => return None,
            Step::Jump(maneuver) => {
                if fighter.bot.jump_until.is_none() {
                    fighter.bot.jump_until = Some(time + 2.8);
                    fighter.bot.jump = JumpProgress::default();
                }
                let landed = if fighter.bot.jump_until.is_some_and(|until| time < until) {
                    match fighter.bot.jump.command(maneuver, &fighter.walker) {
                        JumpControl::Drive { movement, jump } => {
                            return Some(Command {
                                jump,
                                normal_jump: true,
                                ..drive(fighter, movement, dt)
                            });
                        }
                        JumpControl::Landed => true,
                        JumpControl::Failed => false,
                    }
                } else {
                    false
                };
                fighter.bot.jump_until = None;
                if !landed {
                    fighter.bot.avoid_waypoint(maneuver.end, time + 18.0);
                }
                fighter.bot.goal = None;
                fighter.bot.rethink_at = time + if landed { 0.0 } else { 0.4 };
                return Some(Command::default());
            }
            Step::Teleport(position) => {
                if time >= fighter.bot.rethink_at {
                    fighter.bot.avoid_waypoint(position, time + 4.0);
                    fighter.bot.goal = None;
                    fighter.bot.portal_clear = None;
                    return None;
                }
                if let Some(radius) =
                    crate::teleport::clear_radius(&map.teleporters, fighter.portal, position)
                {
                    let current = fighter.walker.position;
                    let clear = fighter.bot.portal_clear.or_else(|| {
                        navigation::portal_clearance(&map.collision, current, position, radius)
                    });
                    if let Some(clear) = clear {
                        if fighter.bot.portal_clear.is_none() {
                            fighter.bot.rethink_at = time + 2.5;
                        }
                        fighter.bot.portal_clear = Some(clear);
                        return Some(steer(fighter, clear, dt));
                    }
                    return Some(Command::default());
                }
                fighter.bot.portal_clear = None;
                return Some(steer(fighter, position, dt));
            }
            Step::Lift(ride) => {
                let travel = map.movers[ride.mover]
                    .lift_ride_seconds()
                    .unwrap_or_default();
                fighter.bot.lift = Some(ActiveLift {
                    ride,
                    phase: LiftPhase::Board,
                    expires: time + 2.0 * travel + 8.0,
                });
            }
        }
    }
    let lift = fighter.bot.lift.as_mut().unwrap();
    let mover = &map.movers[lift.ride.mover];
    let destination = lift.ride.from.opposite();
    let position = fighter.walker.position;
    let reached_exit = lift.phase == LiftPhase::Leave
        && fighter.walker.grounded
        && !mover.has_rider(&fighter.walker)
        && near_waypoint(lift.ride.exit, position);
    if time >= lift.expires || reached_exit {
        fighter.bot.lift = None;
        fighter.bot.goal = None;
        fighter.bot.rethink_at = time;
        return Some(Command::default());
    }
    let target = match lift.phase {
        LiftPhase::Board => {
            if !mover.lift_at(lift.ride.from) {
                lift.ride.entry
            } else {
                let board = mover.lift_board_position(lift.ride.from);
                if mover.has_rider(&fighter.walker)
                    && (board.0 - position.0).hypot(board.1 - position.1) < 34.0
                {
                    lift.phase = LiftPhase::Ride;
                    return Some(Command::default());
                }
                board
            }
        }
        LiftPhase::Ride if mover.lift_at(destination) => {
            lift.phase = LiftPhase::Leave;
            lift.ride.exit
        }
        LiftPhase::Ride => return Some(Command::default()),
        LiftPhase::Leave => lift.ride.exit,
    };
    let jump = lift.phase == LiftPhase::Leave
        && target.2 - position.2 > map.collision.profile.step_height
        && (target.0 - position.0).hypot(target.1 - position.1) < 130.0;
    Some(Command {
        jump,
        ..steer(fighter, target, dt)
    })
}

fn fighter_loop<'a>(
    fighter: &Fighter,
    map: &'a Map,
) -> Option<&'a std::sync::Arc<crate::sound::Wave>> {
    if fighter.health == 0 {
        return None;
    }
    let art = map.arsenal.get(&fighter.weapon)?;
    match fighter.pulse {
        Some((true, _)) => art.alternate.as_ref(),
        Some((false, _)) => art.fire.as_ref(),
        None if fighter.minigun_firing => art.fire.as_ref(),
        None if fighter.hammer_charge.is_some() => art.charge_loop.as_ref(),
        None => None,
    }
}

fn near_waypoint(waypoint: Vec3, position: Vec3) -> bool {
    let delta = waypoint - position;
    delta.0.hypot(delta.1) < WAYPOINT_RADIUS && delta.2.abs() < 56.0
}

fn safe_combat_move(map: &Map, walker: &Walker, desired: Vec3) -> Vec3 {
    let origin = walker.position;
    if !walker.grounded || map.collision.regions.at(origin).water {
        return desired;
    }
    let safe = |movement: Vec3| {
        let speed = movement.0.hypot(movement.1);
        if speed < 0.01 {
            return true;
        }
        let step = movement * ((PLAYER_RADIUS + 52.0 * speed.min(1.0)) / speed);
        let point = origin + step;
        let ground = map.collision.ray(point, Vec3(0.0, 0.0, -95.0));
        map.collision.ray(origin, step).is_none()
            && ground.is_some_and(|ground| {
                let zone = map.collision.regions.at(ground + Vec3(0.0, 0.0, 4.0));
                !zone.pain && !zone.water
            })
    };
    if safe(desired) {
        desired
    } else {
        let [x, y] = [Vec3(desired.0, 0.0, 0.0), Vec3(0.0, desired.1, 0.0)];
        [x, y]
            .into_iter()
            .filter(|&movement| safe(movement))
            .max_by(|a, b| a.dot(*a).total_cmp(&b.dot(*b)))
            .unwrap_or_default()
    }
}

fn movement_input(movement: Vec3, yaw: f32) -> [f32; 2] {
    let (sin, cos) = yaw.sin_cos();
    [
        movement.dot(Vec3(cos, sin, 0.0)),
        movement.dot(Vec3(-sin, cos, 0.0)),
    ]
}

fn evade(fighter: &Fighter, direction: Vec3, dt: f32) -> Command {
    if fighter.bot.target.is_some() {
        Command {
            movement: movement_input(direction, fighter.yaw),
            ..Command::default()
        }
    } else {
        drive(fighter, direction, dt)
    }
}

fn steer(fighter: &Fighter, point: Vec3, dt: f32) -> Command {
    let delta = point - fighter.walker.position;
    let distance = delta.0.hypot(delta.1);
    if distance < 10.0 {
        return Command::default();
    }
    let speed = (distance / 145.0).clamp(0.19, 0.8);
    drive(
        fighter,
        Vec3(delta.0, delta.1, 0.0) * (speed / distance),
        dt,
    )
}

fn drive(fighter: &Fighter, movement: Vec3, dt: f32) -> Command {
    let speed = movement.0.hypot(movement.1);
    if speed < 0.001 {
        return Command::default();
    }
    let (turn, _) = aim_error(movement, fighter.yaw, fighter.pitch);
    let yaw_change = turn.clamp(-4.6 * dt, 4.6 * dt);
    Command {
        movement: movement_input(movement, fighter.yaw + yaw_change),
        look: [yaw_change, -fighter.pitch * (dt * 4.0).min(1.0)],
        ..Command::default()
    }
}

fn pickup_order(
    nearby: &mut Vec<(f32, usize)>,
    fighters: &[Fighter],
    position: Vec3,
    radius: f32,
    height: f32,
) {
    nearby.clear();
    nearby.extend(fighters.iter().enumerate().filter_map(|(id, fighter)| {
        let delta = fighter.walker.position - position;
        (fighter.health > 0
            && delta.2.abs() <= height + PLAYER_HEIGHT
            && delta.0.hypot(delta.1) <= radius + PLAYER_RADIUS)
            .then_some((delta.dot(delta), id))
    }));
    nearby.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
}

fn equip_pickup(
    arsenal: &std::collections::HashMap<Weapon, WeaponAssets>,
    fighter: &mut Fighter,
    new_weapon: Option<Weapon>,
    time: f32,
    sounds: &mut SoundEvents,
    local: bool,
) {
    if let Some(weapon) = new_weapon
        && (fighter.ammo() == Some(0)
            || weapon.switch_priority() > fighter.weapon.switch_priority())
    {
        fighter.equip(arsenal, weapon, time, sounds, local);
    }
}

fn take_item(
    arsenal: &std::collections::HashMap<Weapon, WeaponAssets>,
    fighter: &mut Fighter,
    item: Item,
    time: f32,
) -> bool {
    match item {
        Item::Health(amount, limit) if fighter.health < limit => {
            fighter.health = fighter.health.saturating_add(amount).min(limit);
        }
        Item::Armor(kind) => return kind.pickup(&mut fighter.armor).is_some(),
        Item::Power(power, charge) if fighter.power.wants(power, charge, time) => match power {
            Powerup::Boots => fighter.power.boot_charges = charge,
            Powerup::Damage => fighter.power.amp_until = time + f32::from(charge) * 0.1,
            Powerup::Invisibility => {
                fighter.power.invis_until = time + (f32::from(charge) + 1.0) * 0.5
            }
        },
        Item::Gun(weapon) => return fighter.inventory.pickup(arsenal, weapon),
        Item::Ammo(weapon, amount) => return fighter.inventory.grant_ammo(arsenal, weapon, amount),
        _ => return false,
    }
    true
}

fn spawn_body_gibs(
    map: &Map,
    fighter: &Fighter,
    time: f32,
    head_only: bool,
    seed: &mut u32,
    sounds: &mut SoundEvents,
) -> Option<(usize, dm_training::gibs::Gibs)> {
    let family = fighter
        .character(map)
        .map_or(Some(0), |(_, model)| model.gib_family)?;
    let art = map.player_gibs[family].as_ref()?;
    let mut chunks = dm_training::gibs::Gibs::spawn(
        art,
        fighter.walker.position,
        fighter.walker.velocity() * art.mass,
        PLAYER_HEIGHT,
        time,
        seed,
    );
    if head_only {
        chunks.only_part(1);
    } else {
        sounds.extend_at(
            map.player_gib_sound.iter().cloned(),
            fighter.walker.position,
            CONTACT_SOUND_RADIUS,
            1.0,
        );
    }
    Some((family, chunks))
}

fn nearest_hit(
    fighters: &[Fighter],
    owner: usize,
    start: Vec3,
    delta: Vec3,
    extent: [f32; 2],
) -> Option<(usize, f32)> {
    fighters
        .iter()
        .enumerate()
        .filter(|(id, fighter)| *id != owner && fighter.health > 0)
        .filter_map(|(id, fighter)| {
            let fraction = cylinder_hit(
                start - fighter.walker.position,
                delta,
                PLAYER_RADIUS + extent[0],
                PLAYER_HEIGHT + extent[1],
            )?;
            (fraction < 1.0).then_some((id, fraction))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

fn distance_squared(a: Vec3, b: Vec3) -> f32 {
    let delta = a - b;
    delta.dot(delta)
}

fn allied(a: Option<usize>, b: Option<usize>) -> bool {
    a.is_some() && a == b
}

fn shuffle_characters(
    characters: &crate::props::characters::Characters,
    mut seed: u32,
) -> Vec<usize> {
    let mut models = vec![Vec::new(); characters.models.len()];
    for (index, character) in characters.roster.iter().enumerate().skip(1) {
        models[character.model].push(index);
    }
    // Draw one face from each model before repeating a model.
    let mut order = (0..models.len()).collect::<Vec<_>>();
    shuffle(&mut order, &mut seed);
    for group in &mut models {
        shuffle(group, &mut seed);
    }
    let mut pool = Vec::new();
    while models.iter().any(|group| !group.is_empty()) {
        pool.extend(order.iter().filter_map(|&model| models[model].pop()));
    }
    pool
}

fn shuffle<T>(items: &mut [T], seed: &mut u32) {
    for index in (1..items.len()).rev() {
        ballistics::jitter(seed);
        items.swap(index, (*seed >> 16) as usize % (index + 1));
    }
}

fn usable_start(map: &Map, index: usize) -> Option<Vec3> {
    let start = map.starts[index];
    let walker = Walker::spawn(&map.collision, start.position);
    let zone = map.collision.regions.at(walker.position);
    (start.enabled
        && walker.grounded
        && !zone.water
        && !zone.pain
        && map.collision.player_fits(walker.position))
    .then_some(walker.position)
}

fn aim_error(delta: Vec3, yaw: f32, pitch: f32) -> (f32, f32) {
    (
        angle_delta(delta.1.atan2(delta.0), yaw),
        delta.2.atan2(delta.0.hypot(delta.1)) - pitch,
    )
}

fn angle_delta(target: f32, current: f32) -> f32 {
    (target - current + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
        - std::f32::consts::PI
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::package::Package;

    #[test]
    #[ignore = "requires the reference-client game and map"]
    fn facing_worlds_teams_arm_and_leave_base_while_guards_stay() {
        let path = std::path::Path::new("local/reference-client/Maps/CTF-Face.unr");
        let bytes = std::fs::read(path).unwrap();
        let mut map = Map::load(&Package::read(&bytes).unwrap(), Some(path)).unwrap();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::CaptureTheFlag,
                bots: 5,
                ..Rules::default()
            },
        );
        game.fighters[0].protected_until = f32::INFINITY;
        let mut armed = [false; 6];
        let mut advanced = [false; 6];
        let mut armed_attack = [false; 6];
        for _ in 0..120 * 60 {
            game.step(&mut map, Command::default(), 1.0 / 120.0);
            for (id, bot) in game.fighters.iter().enumerate().skip(1) {
                let ready = Weapon::ALL.into_iter().any(|weapon| {
                    weapon.switch_priority() > Weapon::Enforcer.switch_priority()
                        && bot.inventory.usable(weapon)
                });
                armed[id] |= ready;
                let team = bot.team.unwrap();
                let home = map.flag_bases[team].unwrap();
                let enemy = map.flag_bases[1 - team].unwrap();
                let advance = (bot.walker.position - home).dot(unit(enemy - home));
                advanced[id] |= advance > 2700.0 && bot.health > 0;
                armed_attack[id] |= ready && advance > 2700.0 && bot.health > 0;
            }
        }
        eprintln!("Facing Worlds armed: {armed:?}, left island: {advanced:?}");
        assert!(armed[1..].iter().filter(|&&ready| ready).count() >= 4);
        assert!(advanced[3] || advanced[5], "blue team stayed at base");
        assert!(advanced[2] || advanced[4], "red team stayed at base");
        assert!(
            armed_attack[3] || armed_attack[5],
            "blue raiders never left with a usable gun"
        );
        assert!(
            armed_attack[2] || armed_attack[4],
            "red raiders never left with a usable gun"
        );
        assert!(
            armed[1] && !advanced[1],
            "blue guard abandoned its side of the map"
        );
    }

    #[test]
    #[ignore = "requires the reference-client game and map"]
    fn facing_worlds_draws_shock_beam_and_locates_bot_radio() {
        let path = std::path::Path::new("local/reference-client/Maps/CTF-Face.unr");
        let bytes = std::fs::read(path).unwrap();
        let map = Map::load(&Package::read(&bytes).unwrap(), Some(path)).unwrap();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::CaptureTheFlag,
                bots: 1,
                ..Rules::default()
            },
        );
        game.time = 2.0;
        let player = &mut game.fighters[0];
        player.walker = Walker::spawn(&map.collision, Vec3(2540.0, 161.0, -1380.0));
        player.yaw = 0.08;
        player.pitch = 0.0;
        player.inventory.grant_weapon(&map.arsenal, Weapon::Shock);
        player.weapon = Weapon::Shock;
        let mut sounds = SoundEvents::default();
        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut Vec::new(),
            &mut sounds,
        );
        assert_eq!(game.fighters[0].fired_at, game.time);
        game.time += 0.025;
        let camera = game.player_view(&map);
        let mut with_beam = crate::render::Frame::new();
        with_beam.draw_deathmatch(&map, &camera, &game, 95.0, 1.0, false);
        game.shock = shock::Shots::default();
        let mut without_beam = crate::render::Frame::new();
        without_beam.draw_deathmatch(&map, &camera, &game, 95.0, 1.0, false);
        assert_ne!(with_beam.pixels, without_beam.pixels);

        let asteroid = map
            .starts
            .iter()
            .map(|start| start.position)
            .chain([game.fighters[0].walker.position])
            .find(|&point| map.location_name(point) == Some("Asteroid"))
            .expect("stock Facing Worlds asteroid zone");
        game.fighters[1].team = game.fighters[0].team;
        game.fighters[1].walker.position = asteroid;
        game.report_frag(1, Some(1));
        game.say(&map, 1, radio::Call::Team(13, 15.0));
        game.radio.update(game.time, &mut sounds);
        game.time += 0.16;
        assert_eq!(game.speech_location(), Some("Asteroid"));
        assert_eq!(game.recent_frags().count(), 1);
        assert!(map.hud.radio_fonts.iter().all(Option::is_some));
    }

    fn arena() -> Map {
        let path = std::path::Path::new("local/goty/Maps/DM-Deck16][.unr");
        let bytes = std::fs::read(path).unwrap();
        Map::load(&Package::read(&bytes).unwrap(), Some(path)).unwrap()
    }

    fn flight_fixture() -> (Map, Match) {
        let mut map = arena();
        map.collision = crate::collision::Collision::test_world();
        map.collision
            .add_box(Vec3(-900.0, -900.0, -96.0), Vec3(900.0, 900.0, 0.0));
        map.starts = vec![
            crate::map::Start {
                position: Vec3(0.0, 0.0, 39.2),
                yaw: 0.0,
                enabled: true,
            },
            crate::map::Start {
                position: Vec3(520.0, 325.0, 39.2),
                yaw: std::f32::consts::PI,
                enabled: true,
            },
        ];
        map.navigation_points.clear();
        map.movers.clear();
        map.lift_exits.clear();
        map.teleporters.clear();
        map.props.clear();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        let player = &mut game.fighters[0];
        player
            .inventory
            .grant_weapon(&map.arsenal, Weapon::Redeemer);
        player
            .inventory
            .grant_ammo(&map.arsenal, Weapon::Redeemer, 1);
        player.weapon = Weapon::Redeemer;
        (map, game)
    }

    #[test]
    #[ignore = "requires the local GOTY map"]
    fn match_preview_freezes_round_and_consumes_the_start_button() {
        for start in [
            Command {
                jump: true,
                ..Command::default()
            },
            Command {
                primary: true,
                ..Command::default()
            },
        ] {
            let (mut map, game) = flight_fixture();
            let mut game = game.with_preview(&map);
            let mut clock = Timestep::default();
            let spawn_eye = game.player_view(&map).position;
            let bot_position = game.fighters[1].walker.position;
            let round_time = game.remaining();

            clock.advance(&mut game, &mut map, start, [false; 2], false, 1.0 / 60.0);
            assert!(
                game.waiting_to_start(),
                "a button held while loading should not start the match"
            );
            let fly = Command {
                movement: [1.0, 0.0],
                look: [0.0, 0.5],
                ..Command::default()
            };
            for _ in 0..120 {
                clock.advance(
                    &mut game,
                    &mut map,
                    Command {
                        look: [0.0; 2],
                        ..fly
                    },
                    [false; 2],
                    false,
                    1.0 / 60.0,
                );
            }
            clock.advance(&mut game, &mut map, fly, [false; 2], false, 1.0 / 60.0);
            let preview = game.player_view(&map);
            assert!(preview.position.0 > spawn_eye.0 + 100.0 && preview.pitch > 0.4);
            assert_eq!(game.time, 0.0);
            assert_eq!(game.remaining(), round_time);
            assert_eq!(
                (game.fighters[1].walker.position - bot_position)
                    .dot(game.fighters[1].walker.position - bot_position),
                0.0
            );

            let scene_time = game.scene_time();
            clock.advance(&mut game, &mut map, start, [false; 2], false, 1.0 / 120.0);
            assert!(!game.waiting_to_start());
            assert_eq!(game.remaining(), round_time);
            assert_eq!(game.scene_time(), scene_time);
            assert!(game.player_view(&map).position.0 < preview.position.0 - 100.0);
            for _ in 0..90 {
                clock.advance(&mut game, &mut map, start, [false; 2], false, 1.0 / 60.0);
            }
            assert!(game.remaining() < round_time);
            assert_eq!(game.fighters[0].fired_count, 0);
            assert!(game.fighters[0].walker.grounded);

            game.finished = true;
            game.step(
                &mut map,
                Command {
                    restart: true,
                    ..Command::default()
                },
                1.0 / 120.0,
            );
            assert!(game.waiting_to_start());
            assert_eq!(game.remaining(), round_time);
        }
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn hammer_pushes_a_teammate_and_plays_the_matching_radio_caption() {
        use crate::props::characters::VoiceGroup;
        let (map, mut game) = flight_fixture();
        game.time = 3.0;
        game.fighters[0].team = Some(0);
        game.fighters[1].team = Some(0);
        game.fighters[0].yaw = 0.0;
        game.fighters[0].weapon = Weapon::Hammer;
        game.fighters[1].walker = Walker::spawn(&map.collision, Vec3(62.0, 0.0, 39.2));
        let voice = &game.fighters[1].character(&map).unwrap().1.voice;
        let line = voice.variant(VoiceGroup::FriendlyFire, 4).unwrap();
        let mut hits = Vec::new();
        let mut sounds = SoundEvents::default();
        game.fire_hammer(
            &map,
            0,
            Command {
                alternate: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert_eq!(hits.len(), 1);
        let hit = hits.pop().unwrap();
        assert_eq!(hit.victim, 1);
        game.apply_hit(&map, hit, &mut sounds);
        game.radio.update(game.time, &mut sounds);
        assert_eq!(game.fighters[1].health, 100);
        let velocity = game.fighters[1].walker.velocity();
        assert!(velocity.0 > 40.0 && velocity.2 > 10.0, "{velocity:?}");
        assert!(
            sounds
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, &line.wave))
        );
        let (name, caption, team, portrait) = game.speech(&map).unwrap();
        assert_eq!(name, game.fighter_label(1));
        assert!(!caption.is_empty());
        assert_eq!(caption, line.text);
        assert_eq!(team, Some(0));
        assert!(portrait.is_some());

        game.time = 6.0;
        game.fighters[0].hammer_charge = Some(4.0);
        game.fighters[1].walker = Walker::spawn(&map.collision, Vec3(62.0, 0.0, 39.2));
        game.fire_hammer(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert_eq!(hits.len(), 1);
        let hit = hits.pop().unwrap();
        assert_eq!(hit.victim, 1);
        game.apply_hit(&map, hit, &mut sounds);
        let charged = game.fighters[1].walker.velocity();
        assert!(
            charged.0 > velocity.0 && charged.2 > velocity.2,
            "{charged:?}"
        );
        assert_eq!(game.fighters[1].health, 100);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn radio_filters_teams_and_keeps_capture_speaker_with_the_audio() {
        let (map, mut game) = flight_fixture();
        game.fighters[0].team = Some(0);
        game.fighters[1].team = Some(1);
        let mut sounds = SoundEvents::default();
        game.say(&map, 1, radio::Call::Team(2, 10.0));
        game.radio.update(game.time, &mut sounds);
        assert!(game.speech(&map).is_none());
        assert_eq!(sounds.len(), 0);

        game.fighters[1].team = Some(0);
        let bot_model = game.fighters[1].character(&map).unwrap().1;
        for (index, wait) in [
            (2, 10.0),
            (13, 25.0),
            (12, 10.0),
            (14, 15.0),
            (5, 10.0),
            (10, 10.0),
        ] {
            let wave = bot_model
                .voice
                .line(crate::props::characters::VoiceGroup::Team, index)
                .unwrap_or_else(|| panic!("missing stock team call {index}"));
            game.time += 4.0;
            game.say(&map, 1, radio::Call::Team(index, wait));
            game.radio.update(game.time, &mut sounds);
            let (_, text, _, _) = game.speech(&map).expect("active team call");
            assert_eq!(text, wave.text, "team call {index}");
            assert!(!text.trim().is_empty(), "team call {index} has no caption");
            assert!(
                sounds
                    .waves()
                    .any(|w| std::sync::Arc::ptr_eq(w, &wave.wave))
            );
        }
        game.report_capture(1, None);
        game.radio.update(game.time, &mut sounds);
        let (speaker, text, _, _) = game.speech(&map).unwrap();
        assert_eq!(speaker, game.fighter_label(1));
        assert_eq!(text, "Flag captured");

        let hud = crate::hud::Hud::new();
        let mut frame = crate::render::Frame::new();
        let entering = hud.draw_deathmatch(&mut frame, &game, &map, false, true, "");
        let first_frame = frame.pixels.clone();
        game.time += 0.15;
        frame.pixels.fill(0);
        assert_eq!(
            hud.draw_deathmatch(&mut frame, &game, &map, false, true, ""),
            entering
        );
        assert_ne!(
            frame.pixels, first_frame,
            "the speaker portrait should slide in"
        );
        let speaking = frame.pixels.clone();
        game.time += 4.0;
        frame.pixels.fill(0);
        hud.draw_deathmatch(&mut frame, &game, &map, false, true, "");
        assert!(game.speech(&map).is_none());
        let changed = (15..92)
            .flat_map(|y| (6..170).map(move |x| y * frame.width + x))
            .filter(|&index| speaking[index] != frame.pixels[index])
            .count();
        assert!(changed > 1_000, "radio panel changed {changed} pixels");
    }

    #[test]
    #[ignore = "requires the local GOTY assets"]
    fn walking_jump_plays_contact_only_on_touchdown() {
        let (mut map, mut game) = flight_fixture();
        game.fighters.truncate(1);
        let audio = game.fighters[0].actor_audio(&map);
        let jump = audio
            .jump
            .as_ref()
            .or(map.player_audio.jump.as_ref())
            .unwrap()
            .clone();
        let floor = audio
            .land
            .as_ref()
            .or(map.player_audio.land.as_ref())
            .unwrap()
            .clone();
        let launch = game.step(
            &mut map,
            Command {
                jump: true,
                ..Command::default()
            },
            1.0 / 120.0,
        );
        assert!(
            launch
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, &jump))
        );
        assert!(
            !launch
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, &floor))
        );
        for _ in 0..120 {
            let sounds = game.step(&mut map, Command::default(), 1.0 / 120.0);
            let contact = sounds
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, &floor));
            if contact {
                assert!(game.fighters[0].walker.grounded);
                return;
            }
            assert!(!game.fighters[0].walker.grounded);
        }
        panic!("jump did not play its ground contact");
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn shock_combo_gibs_and_stock_kill_announcements_apply_through_match_damage() {
        let (map, mut game) = flight_fixture();
        assert!(map.player_gibs.iter().all(Option::is_some));
        assert!(map.match_announcer.iter().all(Option::is_some));
        game.time = 2.0;
        game.fighters[0].spree = 9;
        game.fighters[1].walker.position = Vec3(100.0, 0.0, 39.2);
        let mut sounds = SoundEvents::default();
        let hit = |kind, damage| Hit {
            point: None,
            kind,
            victim: 1,
            owner: Some(0),
            damage,
            bypass_armor: false,
            impulse: Vec3::default(),
        };
        game.apply_hit(&map, hit(HitKind::Headshot, 100), &mut sounds);
        assert_eq!(game.fighters[1].health, 0);
        assert!(!game.fighters[1].gibbed);
        assert!(game.fighters[1].pose(&map, 1, game.time).is_some());
        assert_eq!(game.body_gibs(&map).count(), 1);
        for sample in [5, 9] {
            assert!(sounds.waves().any(|wave| std::sync::Arc::ptr_eq(
                wave,
                map.match_announcer[sample].as_ref().unwrap()
            )));
        }
        let score = game.fighters[0].score;
        game.time += 0.2;
        game.apply_hit(&map, hit(HitKind::Impact, 100), &mut sounds);
        assert!(game.fighters[1].gibbed);
        assert!(game.fighters[1].pose(&map, 1, game.time).is_none());
        assert!(game.body_gibs(&map).count() >= 4);
        assert_eq!(game.fighters[0].score, score);

        game.fighters[1] = Fighter::spawn(&map, 0, 0.0);
        game.fighters[1].walker.position = Vec3(100.0, 0.0, 39.2);
        game.fighters[1].health = 30;
        let mut hits = Vec::new();
        game.shock_blast(
            &map,
            0,
            shock::Blast::radial(Vec3(120.0, 0.0, 39.2), 250.0, 165.0, 100.0),
            &mut hits,
        );
        for hit in hits {
            game.apply_hit(&map, hit, &mut sounds);
        }
        assert_eq!(game.fighters[1].health, 0);
        assert!(game.fighters[1].gibbed);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn cheat_commands_change_only_the_local_player() {
        let mut map = arena();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        game.time = 2.0;
        let hit = |victim| Hit {
            point: None,
            kind: HitKind::Impact,
            victim,
            owner: Some(1 - victim),
            damage: 20,
            bypass_armor: false,
            impulse: Vec3::default(),
        };
        assert_eq!(game.cheat_command(&map, "god").0, "Enter iamtheone first");
        assert_eq!(game.cheat_command(&map, " IAmTheOne ").0, "Cheats enabled");
        assert_eq!(game.cheat_command(&map, "GOD").0, "God mode on");
        game.cheat_command(&map, "allammo");
        assert!(!game.fighters[0].inventory.owns(Weapon::Rocket));
        game.cheat_command(&map, "loaded");
        assert!(!game.fighters[0].inventory.owns(Weapon::Redeemer));
        assert!(game.fighters[0].inventory.owns(Weapon::Rocket));
        game.cheat_command(&map, "allammo");
        assert_eq!(game.fighters[0].inventory.ammo(Weapon::Rocket), 999);
        assert!(!game.fighters[1].inventory.owns(Weapon::Rocket));
        let mut sounds = SoundEvents::default();
        game.apply_hit(&map, hit(0), &mut sounds);
        game.apply_hit(&map, hit(1), &mut sounds);
        assert_eq!(game.fighters[0].health, 100);
        assert_eq!(game.fighters[0].armor.iter().sum::<u16>(), 150);
        assert_eq!(game.fighters[1].health, 80);
        assert_eq!(game.cheat_command(&map, "god").0, "God mode off");
        game.apply_hit(&map, hit(0), &mut sounds);
        assert!(game.fighters[0].armor.iter().sum::<u16>() < 150);
        game.cheat_command(&map, "god");
        game.cheat_command(&map, "suicide");
        assert_eq!(game.fighters[0].health, 0);
        assert_eq!(game.fighters[0].deaths, 1);
        game.time += RESPAWN_DELAY;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        assert_eq!(game.fighters[0].health, 100);
        assert!(!game.fighters[0].inventory.owns(Weapon::Rocket));
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn cheat_flight_respects_wall_collision_until_ghost() {
        let (mut map, mut game) = flight_fixture();
        map.collision
            .add_box(Vec3(50.0, -500.0, 0.0), Vec3(52.0, 500.0, 200.0));
        game.cheat_command(&map, "iamtheone");
        game.cheat_command(&map, "fly");
        let forward = Command {
            movement: [1.0, 0.0],
            ..Command::default()
        };
        game.step(&mut map, forward, 0.125);
        assert!(game.fighters[0].walker.position.0 < 50.0);
        game.cheat_command(&map, "ghost");
        game.step(&mut map, forward, 0.02);
        assert_eq!(
            game.cheat_command(&map, "walk").0,
            "Move out of solid geometry first"
        );
        game.step(&mut map, forward, 0.2);
        assert!(game.fighters[0].walker.position.0 > 52.0);
        assert_eq!(game.cheat_command(&map, "walk").0, "Walking");
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn assault_objective_events_switch_sides_and_reset_for_rematch() {
        use crate::assault::{AssaultMap, Fort, Relay, RelayAction, Volume};

        let (mut map, _) = flight_fixture();
        map.start_teams = vec![Some(1), Some(0)];
        let fort = |position, touch, final_fort, event| Fort {
            volume: Volume {
                position,
                radius: 32.0,
                height: 60.0,
            },
            destination: position,
            name: "Objective".into(),
            message: "Complete".into(),
            health: 1,
            priority: 0,
            touch,
            final_fort,
            event,
            fallback: None,
            tag: None,
            damage_events: Vec::new(),
        };
        let final_point = Vec3(350.0, 0.0, 39.2);
        map.assault = Some(AssaultMap {
            seconds: 300,
            forts: vec![
                fort(Vec3(180.0, 0.0, 39.2), false, false, Some(1)),
                fort(final_point, true, true, None),
            ],
            relays: vec![
                Relay {
                    tag: 1,
                    action: RelayAction::Dispatch(vec![(0.0, 2), (0.1, 2)]),
                },
                Relay {
                    tag: 2,
                    action: RelayAction::Count { count: 2, event: 3 },
                },
                Relay {
                    tag: 3,
                    action: RelayAction::Starts(vec![0]),
                },
                Relay {
                    tag: 4,
                    action: RelayAction::Starts(vec![1]),
                },
            ],
            triggers: Vec::new(),
            turrets: Vec::new(),
            turret_smoke: None,
            effects: crate::assault::Effects::default(),
            tutorial: None,
            briefing: Vec::new(),
            end_camera: Some(crate::assault::EndCamera {
                position: Vec3(128.0, 192.0, 120.0),
                rotation: Vec3(-0.4, 0.3, 0.0),
                event: Some(4),
                delay: Some(2.0),
            }),
        });
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::Assault,
                bots: 1,
                ..Rules::default()
            },
        );
        let mut sound = SoundEvents::default();
        let mut hits = Vec::new();
        game.time = 2.0;
        game.fighters[1].walker.position = final_point;
        game.fire_step(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            1.0 / 120.0,
            &mut hits,
            &mut sound,
        );
        game.assault
            .as_mut()
            .unwrap()
            .tick(&mut map, &game.fighters, 2.0, &mut sound);
        assert_eq!(game.assault_status(&map).unwrap().completed, 1);
        assert!(map.starts[0].enabled);
        game.assault
            .as_mut()
            .unwrap()
            .tick(&mut map, &game.fighters, 2.2, &mut sound);
        assert!(!map.starts[0].enabled);
        game.fighters[0].walker.position = final_point;
        game.fighters[1].walker.position = map.starts[1].position;
        game.time = 2.3;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        assert_eq!(game.assault_status(&map).unwrap().completed, 2);
        assert!(
            !map.starts[1].enabled,
            "the end camera's event must fire when the objective completes"
        );
        let shot = game.render_view(&map, 1.0);
        assert!(distance_squared(shot.position, Vec3(128.0, 192.0, 120.0)) < 0.001);
        assert_eq!((shot.pitch, shot.yaw), (-0.4, 0.3));
        game.time = 4.4;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        let status = game.assault_status(&map).unwrap();
        assert_eq!(
            (status.half, status.attacking, status.completed),
            (2, false, 0)
        );
        assert!(map.starts[0].enabled);
        assert!(map.starts[1].enabled);
        assert!(game.assault_end_camera(&map).is_none());
        assert_eq!(game.remaining(), 3);
        assert!(distance_squared(game.fighters[0].walker.position, map.starts[1].position) < 1.0);
        game.time = 3.0;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        assert!(game.finished);
        assert_eq!(game.winner(), Some(0));
        game.step(
            &mut map,
            Command {
                restart: true,
                ..Command::default()
            },
            1.0 / 120.0,
        );
        assert_eq!(game.assault_status(&map).unwrap().half, 1);
        assert!(!game.finished);
    }

    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn assault_turrets_obey_cover_team_changes_and_map_shutdown_events() {
        for name in ["AS-Frigate.unr", "AS-Guardia.unr", "AS-Mazon.unr"] {
            let path = std::path::Path::new("local/reference-client/Maps").join(name);
            let bytes = std::fs::read(&path).unwrap();
            let mut map_data = Map::load(&Package::read(&bytes).unwrap(), Some(&path))
                .unwrap()
                .assault
                .unwrap();
            map_data.turrets.truncate(1);
            map_data.forts.clear();
            map_data.relays.clear();
            map_data.triggers.clear();
            let turret = &mut map_data.turrets[0];
            turret.volume.position = Vec3(0.0, 0.0, if turret.minigun { 24.0 } else { 145.0 });
            turret.tag = Some(900);
            turret.yaw = 0.0;
            let minigun = turret.minigun;
            let (mut map, _) = flight_fixture();
            map.assault = Some(map_data);
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    mode: Mode::Assault,
                    bots: 1,
                    ..Rules::default()
                },
            );
            game.fighters[0].walker.position = Vec3(220.0, 0.0, 45.0);
            game.fighters[1].walker.position = Vec3(220.0, 130.0, 45.0);
            let in_cover = map
                .collision
                .add_box(Vec3(130.0, -55.0, 0.0), Vec3(150.0, 55.0, 200.0));
            let mut observed = [false; 2];
            let mut sound = SoundEvents::default();
            let mut tick = |round: &mut assault::Round,
                            map: &Map,
                            fighters: &[Fighter],
                            from: u32,
                            to: u32| {
                let mut effects = ballistics::Effects::default();
                let mut marks = decals::Marks::default();
                let mut shock = shock::Shots::default();
                let mut totals = [0u16; 2];
                for tick in from..to {
                    let (hits, _) = round.defenses.tick(
                        map,
                        fighters,
                        round.attack_team,
                        tick as f32 / 120.0,
                        1.0 / 120.0,
                        1.0,
                        &[],
                        &mut shock,
                        &mut effects,
                        &mut marks,
                        &mut sound,
                    );
                    for hit in hits {
                        totals[hit.victim] = totals[hit.victim].saturating_add(hit.damage);
                    }
                    observed[0] |= !round.defenses.shots.is_empty();
                    observed[1] |= minigun
                        && round.defenses.guns[0].deployed(
                            &map.assault.as_ref().unwrap().turrets[0],
                            tick as f32 / 120.0,
                        );
                }
                totals
            };
            let round = game.assault.as_mut().unwrap();
            assert_eq!(
                tick(round, &map, &game.fighters, 120, 600),
                [0, 0],
                "{name} fired through a wall"
            );
            map.collision.set_box(
                in_cover,
                Vec3(-200.0, -120.0, 0.0),
                Vec3(-180.0, -100.0, 200.0),
            );
            let totals = tick(round, &map, &game.fighters, 600, 1200);
            assert!(totals[0] > 0 && totals[1] == 0, "{name} damage {totals:?}");
            round.defenses.damage(0, 1000, 10.0);
            assert!(!round.defenses.guns[0].targetable());
            tick(round, &map, &game.fighters, 3200, 3210);
            assert!(round.defenses.guns[0].targetable());
            round.emit(27.0, 900, true);
            round.tick(&mut map, &game.fighters, 27.0, &mut SoundEvents::default());
            tick(round, &map, &game.fighters, 6000, 6010);
            assert!(
                !round.defenses.guns[0].targetable(),
                "{name} reactivated after scripted shutdown"
            );
            let mut second = assault::Round::new(map.assault.as_ref().unwrap(), 1, Some(None));
            let totals = tick(&mut second, &map, &game.fighters, 120, 720);
            assert!(
                totals[0] == 0 && totals[1] > 0,
                "{name} did not change its target after role swap: {totals:?}"
            );
            assert!(if minigun { observed[1] } else { observed[0] });
            assert!(sound.len() > 0);
        }
    }

    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn assault_tutorial_plays_its_briefing_then_unlocks_the_exercise() {
        use crate::assault::Target;
        let path = std::path::Path::new("local/reference-client/Maps/AS-Tutorial.unr");
        let bytes = std::fs::read(path).unwrap();
        let package = Package::read(&bytes).unwrap();
        let mut map = Map::load(&package, Some(path)).unwrap();
        let data = map.assault.as_ref().unwrap();
        let tutorial = data.tutorial.as_ref().expect("TrainingAS and TutVoiceAS");
        assert_eq!(tutorial.lessons.len(), 12);
        let completion = tutorial
            .completion
            .clone()
            .expect("exercise completion voice");
        let lessons: Vec<_> = tutorial
            .lessons
            .iter()
            .map(|lesson| (lesson.subtitle.clone(), lesson.audio.clone()))
            .collect();
        let protected = data
            .forts
            .iter()
            .position(|fort| fort.tag.is_some() && fort.tag == tutorial.protected_fort)
            .unwrap();
        let final_fort = data.forts.iter().position(|fort| fort.final_fort).unwrap();
        let bots = tutorial.bots;
        let allies = tutorial.allies;
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::Assault,
                bots: 8,
                ..Rules::default()
            },
        );
        assert!(game.training_assault());
        assert_eq!(game.fighters.len(), 1);
        let dt = 1.0 / 120.0;
        game.step(&mut map, Command::default(), dt);
        assert!(game.tutorial_subtitle(&map).is_none());
        let mut next = 3.0;
        for (subtitle, voice) in lessons {
            game.time = next;
            let events = game.step(&mut map, Command::default(), dt);
            assert!(!subtitle.is_empty());
            assert_eq!(game.tutorial_subtitle(&map), Some(subtitle.as_str()));
            assert!(
                events
                    .waves()
                    .any(|wave| std::sync::Arc::ptr_eq(wave, &voice))
            );
            assert_eq!(game.fighters.len(), 1);
            next += voice.duration().floor() + 2.0;
        }
        game.damage_objective(&map, 0, Target::Fort(protected), 1000, "shot");
        assert!(game.assault.as_ref().unwrap().active(protected));
        game.time = next;
        game.step(&mut map, Command::default(), dt);
        assert!(game.tutorial_subtitle(&map).is_none());
        assert_eq!(game.fighters.len(), 1 + bots);
        for id in 1..game.fighters.len() {
            assert_eq!(game.fighters[id].team, Some(usize::from(id > allies)));
        }
        let mut sounds = SoundEvents::default();
        let health = game.fighters[0].health;
        game.apply_hit(
            &map,
            Hit {
                point: None,
                kind: HitKind::Impact,
                victim: 0,
                owner: None,
                damage: 100,
                impulse: Vec3::default(),
                bypass_armor: false,
            },
            &mut sounds,
        );
        assert_eq!(game.fighters[0].health, health);
        game.damage_objective(&map, 0, Target::Fort(protected), 1000, "shot");
        assert!(!game.assault.as_ref().unwrap().active(protected));
        game.damage_objective(&map, 0, Target::Fort(final_fort), 1000, "shot");
        game.time += map.assault.as_ref().unwrap().result_delay();
        let events = game.step(&mut map, Command::default(), dt);
        assert!(game.finished && game.winner() == Some(0));
        assert!(game.player_won_assault());
        assert!(
            events
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, &completion))
        );
        #[cfg(windows)]
        {
            use crate::{
                frontend::{Action, Frontend},
                settings::Settings,
            };
            let frontend = Frontend::load(path, false);
            let mut settings = Settings::default();
            let next = frontend.next_ladder_stage(Mode::Assault, 0, &game).unwrap();
            assert!(settings.record_ladder_win(Mode::Assault, 0));
            assert_eq!(next, settings.assault_progress);
            let frigate = frontend.load_ladder(Mode::Assault, next).unwrap();
            let rated = frontend.start_match(
                &frigate,
                0,
                Action::StartLadder(Mode::Assault, next),
                &settings,
            );
            assert_eq!(rated.fighters.len(), 8);
            assert_eq!(
                rated
                    .fighters
                    .iter()
                    .filter(|fighter| fighter.team == Some(0))
                    .count(),
                4
            );
            assert!(!rated.training_assault());
            assert_eq!(
                frontend.next_ladder_stage(Mode::Assault, next, &rated),
                None
            );
            let (allies, enemies) = rated.named_rated_teams().unwrap();
            assert_ne!(allies, enemies);
            assert!(
                rated
                    .fighters
                    .iter()
                    .enumerate()
                    .skip(1)
                    .all(|(id, _)| !rated.fighter_label(id).starts_with("BOT "))
            );
        }
        game.step(
            &mut map,
            Command {
                restart: true,
                ..Command::default()
            },
            dt,
        );
        assert_eq!(game.fighters.len(), 1);
        assert!(!game.finished && game.tutorial_subtitle(&map).is_none());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn deathmatch_training_uses_stock_voices_and_unlocks_the_ladder_after_three_frags() {
        use crate::{
            assault::Target,
            frontend::{Action, Frontend},
            settings::Settings,
        };

        let path = std::path::Path::new("local/reference-client/Maps/DM-Tutorial.unr");
        let frontend = Frontend::load(path, false);
        let mode = Mode::Deathmatch;
        let mut settings = Settings::default();
        let mut map = frontend.load_ladder(mode, 0).unwrap();
        let data = map.dm_training.as_ref().unwrap();
        assert_eq!((data.lessons.len(), data.barrels.len()), (24, 3));
        assert!(
            data.nali_idle
                .frames
                .iter()
                .flatten()
                .any(|face| face.texture.is_some())
        );
        assert!(!data.nali_death.frames.is_empty());
        let gib_art = data.gibs.as_ref().expect("stock NaliCarcass body parts");
        let gib_count = gib_art.parts.len();
        assert!(gib_count >= 5);
        assert!(
            gib_art
                .parts
                .iter()
                .all(|part| part.faces.iter().any(|face| face.texture.is_some()))
        );
        assert!(!gib_art.spurt.frames.is_empty());
        let audio: Vec<_> = data
            .lessons
            .iter()
            .map(|lesson| lesson.audio.clone())
            .collect();
        let shock = map
            .props
            .iter()
            .find(|prop| matches!(prop.item, Some(Item::Gun(Weapon::Shock))))
            .unwrap()
            .position;
        let mut game = frontend.start_match(&map, 0, Action::StartLadder(mode, 0), &settings);
        assert!(game.training_deathmatch());
        assert_eq!(game.fighters.len(), 1);
        assert!(!game.fighters[0].has_weapon());
        assert_eq!(game.training_barrels(&map).count(), 0);
        let dt = 1.0 / 120.0;
        let locker_offsets = map
            .movers
            .iter()
            .map(|mover| mover.offset)
            .collect::<Vec<_>>();
        for (index, voice) in audio.iter().take(23).enumerate() {
            game.time = game.dm_training.as_ref().unwrap().at;
            if [6, 7, 10, 14, 20, 22].contains(&index) {
                game.step(&mut map, Command::default(), dt);
                assert_ne!(game.dm_training.as_ref().unwrap().current, Some(index));
            }
            let mut command = Command::default();
            match index {
                6 => command.movement[1] = 1.0,
                7 => command.jump = true,
                10 => command.look[0] = 0.2,
                14 => game.fighters[0].walker.position = shock,
                15 | 19 => command.primary = true,
                16 => command.alternate = true,
                17 => command.slot = Some(2),
                18 => command.slot = Some(1),
                20 => {
                    for _ in 0..60 {
                        game.step(&mut map, Command::default(), dt);
                    }
                    assert!(game.training_nali(&map).is_some());
                    let position = game.dm_training.as_ref().unwrap().nali.unwrap();
                    let fighter = &mut game.fighters[0];
                    fighter.walker.position = position - Vec3(32.0, 0.0, 0.0);
                    fighter.yaw = 0.0;
                    fighter.pitch = 0.0;
                    fighter.ready_at = game.time;
                    fighter.hammer_charge = Some(game.time - 2.0);
                }
                22 => {
                    assert_eq!(game.training_barrels(&map).count(), 3);
                    for target in 1..=3 {
                        game.damage_objective(&map, 0, Target::Training(target), 1000, "shot");
                    }
                    assert_eq!(game.training_barrels(&map).count(), 0);
                    assert_eq!(game.assault_debris(&map).count(), 36);
                }
                _ => {}
            }
            let events = game.step(&mut map, command, dt);
            assert_eq!(game.dm_training.as_ref().unwrap().current, Some(index));
            assert!(
                events
                    .waves()
                    .any(|wave| std::sync::Arc::ptr_eq(wave, voice))
            );
            assert!(!game.dm_tutorial_subtitle(&map).unwrap().is_empty());
            assert_eq!(game.fighters.len(), 1);
            if index == 20 {
                assert_eq!(game.training_gibs(&map).count(), gib_count);
                assert!(game.training_nali(&map).is_none());
                assert!(game.training_spurts(&map).next().is_some());
                let effect_vertices = |game: &Match| {
                    use crate::render::{Frame, commands::Layer};
                    let mut frame = Frame::hardware(&map);
                    let view = game.render_view(&map, 1.0);
                    frame.draw_deathmatch(&map, &view, game, 90.0, 1.0, false);
                    frame.commands.as_ref().unwrap().passes[Layer::Effects as usize]
                        .batches()
                        .map(|(_, vertices)| vertices.len())
                        .sum::<usize>()
                };
                let with_gibs = effect_vertices(&game);
                let gibs = game.dm_training.as_mut().unwrap().gibs.take();
                assert!(with_gibs > effect_vertices(&game));
                game.dm_training.as_mut().unwrap().gibs = gibs;
            }
            if index == 13 {
                for _ in 0..200 {
                    game.step(&mut map, Command::default(), dt);
                    if map
                        .movers
                        .iter()
                        .zip(&locker_offsets)
                        .any(|(mover, origin)| distance_squared(mover.offset, *origin) > 0.01)
                    {
                        break;
                    }
                }
                assert!(
                    map.movers
                        .iter()
                        .zip(&locker_offsets)
                        .any(|(mover, origin)| distance_squared(mover.offset, *origin) > 0.01)
                );
            }
        }
        game.time = game.dm_training.as_ref().unwrap().at;
        game.step(&mut map, Command::default(), dt);
        assert_eq!(game.fighters.len(), 2);
        assert_eq!(game.fighters[1].ammo(), Some(199));
        assert!(!game.fighter_label(1).starts_with("BOT "));
        assert!(game.dm_tutorial_subtitle(&map).is_none());
        for frag in 1..=3 {
            game.time += 2.0;
            game.apply_hit(
                &map,
                Hit {
                    point: None,
                    kind: HitKind::Impact,
                    victim: 1,
                    owner: Some(0),
                    damage: 1000,
                    impulse: Vec3::default(),
                    bypass_armor: true,
                },
                &mut SoundEvents::default(),
            );
            game.time += 2.0;
            let events = game.step(&mut map, Command::default(), dt);
            assert_eq!(game.fighters[0].score, frag);
            assert_eq!(game.finished, frag == 3);
            if game.finished {
                assert!(
                    events
                        .waves()
                        .any(|wave| std::sync::Arc::ptr_eq(wave, &audio[23]))
                );
            }
        }
        assert_eq!(frontend.next_ladder_stage(mode, 0, &game), Some(1));
        assert!(settings.record_ladder_win(mode, 0));
        assert!(settings.deathmatch_training_complete);
        assert_eq!(settings.deathmatch_progress, 0);
        assert_eq!(settings.ladder_progress(mode), 1);
        assert!(frontend.load_ladder(mode, 1).unwrap().dm_training.is_none());
    }

    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn training_barrel_moves_on_bump_and_shot_then_breaks_at_its_current_position() {
        let path = std::path::Path::new("local/reference-client/Maps/DM-Tutorial.unr");
        let bytes = std::fs::read(path).unwrap();
        let mut map = Map::load(&Package::read(&bytes).unwrap(), Some(path)).unwrap();
        map.collision = crate::collision::Collision::test_world();
        map.collision
            .add_box(Vec3(-400.0, -400.0, -80.0), Vec3(400.0, 400.0, 0.0));
        let data = map.dm_training.as_ref().unwrap();
        let index = data
            .barrels
            .iter()
            .position(|barrel| barrel.pushable && !barrel.fixed && barrel.health > 0)
            .expect("stock pushable barrel with health");
        let push = data.push_sounds[0].clone().unwrap();
        let height = data.barrels[index].volume.height;
        let radius = data.barrels[index].volume.radius;
        let mut game = Match::new(&map, 0, Rules::default());
        let session = game.dm_training.as_mut().unwrap();
        session.barrels_revealed = true;
        let original = Vec3(0.0, 0.0, height + 0.2);
        session.barrels[index].volume.position = original;
        let player = &mut game.fighters[0];
        player.walker = Walker::spawn(
            &map.collision,
            Vec3(-radius - PLAYER_RADIUS - 5.0, 0.0, PLAYER_HEIGHT + 0.2),
        );
        player.yaw = 0.0;
        let mut pushed = false;
        for _ in 0..35 {
            let events = game.step(
                &mut map,
                Command {
                    movement: [1.0, 0.0],
                    ..Command::default()
                },
                1.0 / 120.0,
            );
            pushed |= events
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, &push));
        }
        let moved = game.dm_training.as_ref().unwrap().barrels[index]
            .volume
            .position;
        assert!(moved.0 > 5.0 && pushed, "{moved:?}, push sound {pushed}");

        game.fighters[0].walker.position = Vec3(-250.0, -150.0, PLAYER_HEIGHT + 0.2);
        let session = game.dm_training.as_mut().unwrap();
        session.damage(
            map.dm_training.as_ref().unwrap(),
            index + 1,
            1,
            game.time,
            Vec3(0.0, 5000.0, 0.0),
            "shot",
        );
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        let position = game.dm_training.as_ref().unwrap().barrels[index]
            .volume
            .position;
        assert!(position.1 > moved.1);
        assert!(
            game.objective_target(
                &map,
                0,
                position - Vec3(80.0, 0.0, 0.0),
                Vec3(160.0, 0.0, 0.0)
            )
            .is_some_and(|(_, target)| target == crate::assault::Target::Training(index + 1))
        );
        game.damage_objective(
            &map,
            0,
            crate::assault::Target::Training(index + 1),
            1000,
            "shot",
        );
        assert_eq!(game.training_barrels(&map).count(), 2);
        let chunks = game.assault_debris(&map).collect::<Vec<_>>();
        assert_eq!(chunks.len(), 12);
        assert!(
            chunks
                .iter()
                .all(|(orig, _, _, _)| distance_squared(*orig, position) < 0.01)
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn ranked_deathmatch_uses_stock_rules_and_only_advances_after_a_win() {
        use crate::{
            frontend::{Action, Frontend},
            settings::Settings,
        };
        let path = std::path::Path::new("local/reference-client/Maps/DM-Oblivion.unr");
        let frontend = Frontend::load(path, false);
        let mode = Mode::Deathmatch;
        let mut settings = Settings {
            bot_count: 0,
            frag_limit: 1,
            match_minutes: 1,
            deathmatch_training_complete: true,
            ..Settings::default()
        };
        let dt = 1.0 / 120.0;
        for stage in 1..frontend.ladder_len(mode) {
            let mut map = frontend.load_ladder(mode, stage).unwrap();
            let mut game =
                frontend.start_match(&map, 0, Action::StartLadder(mode, stage), &settings);
            assert!(game.fighters.iter().all(|fighter| fighter.team.is_none()));
            assert!(game.fighters.len() > 1);
            assert!(game.rules.frag_limit >= 10);
            assert_eq!(game.rules.seconds, 0);
            assert_eq!(frontend.next_ladder_stage(mode, stage, &game), None);
            if stage == 1 {
                assert_eq!(game.fighter_label(1), "Blake");
                game.fighters[1].score = game.rules.frag_limit;
                game.step(&mut map, Command::default(), dt);
                assert!(game.finished);
                assert!(!game.player_won_rated_match());
                assert_eq!(frontend.next_ladder_stage(mode, stage, &game), None);
                game.step(
                    &mut map,
                    Command {
                        restart: true,
                        ..Command::default()
                    },
                    dt,
                );
                assert!(!game.finished);
            }
            game.time = 2.0;
            game.fighters[0].score = game.rules.frag_limit - 1;
            game.apply_hit(
                &map,
                Hit {
                    point: None,
                    kind: HitKind::Impact,
                    victim: 1,
                    owner: Some(0),
                    damage: 1000,
                    impulse: Vec3::default(),
                    bypass_armor: true,
                },
                &mut SoundEvents::default(),
            );
            game.step(&mut map, Command::default(), dt);
            assert!(game.player_won_rated_match(), "stage {stage}");
            assert!(settings.record_ladder_win(mode, stage));
            assert_eq!(settings.ladder_progress(mode), stage + 1);
            let expected = (stage + 1 < frontend.ladder_len(mode)).then_some(stage + 1);
            assert_eq!(frontend.next_ladder_stage(mode, stage, &game), expected);
        }
        assert_eq!(settings.assault_progress, 0);
    }

    #[test]
    fn rated_favorite_weapon_bonus_only_applies_to_usable_weapons() {
        let map = arena();
        let mut inventory = Inventory::new(&map);
        inventory.grant_weapon(&map.arsenal, Weapon::Pulse);
        inventory.grant_weapon(&map.arsenal, Weapon::Shock);
        assert_eq!(inventory.preferred(550.0), Weapon::Pulse);
        assert_eq!(
            inventory.preferred_with_favorite(550.0, Some(Weapon::Shock)),
            Weapon::Shock
        );
        assert!(inventory.spend(Weapon::Shock, inventory.ammo(Weapon::Shock)));
        assert_eq!(
            inventory.preferred_with_favorite(550.0, Some(Weapon::Shock)),
            Weapon::Pulse
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn ctf_tutorial_waits_for_flag_actions_and_opens_the_ranked_ladder() {
        use crate::{
            frontend::{Action, Frontend},
            settings::Settings,
        };
        let path = std::path::Path::new("local/reference-client/Maps/CTF-Tutorial.unr");
        let frontend = Frontend::load(path, false);
        let mode = Mode::CaptureTheFlag;
        let mut map = frontend.load_ladder(mode, 0).unwrap();
        let mut settings = Settings::default();
        let mut game = frontend.start_match(&map, 0, Action::StartLadder(mode, 0), &settings);
        let tick =
            |game: &mut Match, map: &mut Map| game.step(map, Command::default(), 1.0 / 120.0);
        let advance = |game: &mut Match, map: &mut Map, lesson| {
            game.time = game.ctf_training.as_ref().unwrap().next_at;
            let sounds = tick(game, map);
            let (text, voice) = &map.ctf_training.as_ref().unwrap().lines[lesson];
            assert_eq!(game.ctf_training.as_ref().unwrap().current, Some(lesson));
            assert!(
                sounds
                    .waves()
                    .any(|sound| std::sync::Arc::ptr_eq(sound, voice))
            );
            assert_eq!(game.ctf_tutorial_subtitle(map), Some(text.as_str()));
            assert!(!text.is_empty());
            assert_eq!(game.tutorial_forces_scoreboard(), (7..13).contains(&lesson));
        };
        assert!(game.training_ctf());
        assert_eq!(game.limits(), (3, 0));
        assert_eq!(game.fighters.len(), 1);
        assert_eq!(game.fighters[0].team, Some(0));
        assert!(map.ctf_icons.iter().all(Option::is_some));
        assert!(map.ctf_training.as_ref().unwrap().teleport.is_some());
        let [home, away] = map.flag_bases.map(Option::unwrap);
        for lesson in 0..=17 {
            advance(&mut game, &mut map, lesson);
            if lesson == 15 {
                let position = game.fighters[0].walker.position;
                assert_eq!((position.0, position.1), (138.0, 1327.0));
                assert!((position.2 + 84.0).abs() < 26.0);
            }
        }
        game.time += 30.0;
        tick(&mut game, &mut map);
        assert_eq!(game.ctf_training.as_ref().unwrap().current, Some(17));
        game.fighters[0].walker.position = away;
        advance(&mut game, &mut map, 18);
        assert_eq!(game.flag_icon_states(), Some([0, 1]));
        for lesson in 19..=20 {
            advance(&mut game, &mut map, lesson);
        }
        game.time += 30.0;
        tick(&mut game, &mut map);
        assert_eq!(game.ctf_training.as_ref().unwrap().current, Some(20));
        game.fighters[0].walker.position = home;
        advance(&mut game, &mut map, 21);
        assert_eq!(game.flag_icon_states(), Some([0, 0]));
        assert_eq!(game.team_scores(), Some([1, 0]));
        for lesson in 22..=25 {
            advance(&mut game, &mut map, lesson);
        }
        game.time = game.ctf_training.as_ref().unwrap().next_at;
        tick(&mut game, &mut map);
        assert!(game.ctf_training.as_ref().unwrap().practice);
        assert_eq!(game.team_scores(), Some([0, 0]));
        assert_eq!(
            game.fighters
                .iter()
                .map(|fighter| fighter.team)
                .collect::<Vec<_>>(),
            [Some(0), Some(0), Some(1), Some(1)]
        );
        assert!(game.ctf_tutorial_subtitle(&map).is_none());
        assert!(!game.rated_capture_required());

        for (id, fighter) in game.fighters.iter_mut().enumerate() {
            fighter.health = if id == 1 { 100 } else { 0 };
        }
        game.objectives.player_captured = false;
        for _ in 0..3 {
            for position in [away, home] {
                game.fighters[1].walker.position = position;
                game.objectives.tick(&map, &mut game.fighters, game.time);
                game.time += 0.25;
            }
        }
        let sounds = tick(&mut game, &mut map);
        assert_eq!(game.team_scores(), Some([3, 0]));
        assert!(game.player_won_rated_match());
        let victory = &map.ctf_training.as_ref().unwrap().lines[26].1;
        assert!(
            sounds
                .waves()
                .any(|sound| std::sync::Arc::ptr_eq(sound, victory))
        );
        assert_eq!(frontend.next_ladder_stage(mode, 0, &game), Some(1));
        assert!(settings.record_ladder_win(mode, 0));
        assert_eq!(settings.ladder_progress(mode), 1);
        assert_eq!(settings.ctf_progress, 0);

        game.restart(&mut map);
        assert_eq!(game.fighters.len(), 1);
        assert_eq!(game.team_scores(), Some([0, 0]));
        assert!(!game.tutorial_forces_scoreboard());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn rated_ctf_ladder_requires_a_personal_capture_on_all_stock_maps() {
        use crate::{
            frontend::{Action, Frontend},
            settings::Settings,
        };
        let path = std::path::Path::new("local/reference-client/Maps/CTF-Niven.unr");
        let frontend = Frontend::load(path, false);
        let mode = Mode::CaptureTheFlag;
        let mut settings = Settings {
            ctf_team: 1,
            ctf_training_complete: true,
            frag_limit: 1,
            bot_count: 0,
            match_minutes: 1,
            ..Settings::default()
        };
        let mut time = 1.0;
        for stage in 1..frontend.ladder_len(mode) {
            let mut map = frontend.load_ladder(mode, stage).unwrap();
            let mut game =
                frontend.start_match(&map, 0, Action::StartLadder(mode, stage), &settings);
            let [home, away] = map.flag_bases.map(Option::unwrap);
            let goal = game.rules.frag_limit;
            assert_eq!(goal, 3);
            assert_eq!(game.rules.seconds, 0);
            assert!(map.ctf_announcer.iter().all(Option::is_some));
            assert!(game.rated_capture_required());
            assert!(game.named_rated_teams().is_some());
            let ally = game
                .fighters
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, fighter)| fighter.team == Some(0))
                .unwrap()
                .0;

            let capture = |game: &mut Match, id, time: &mut f32, map: &Map| {
                for (index, fighter) in game.fighters.iter_mut().enumerate() {
                    fighter.health = if index == id { 100 } else { 0 };
                }
                game.fighters.get_mut(id).unwrap().walker.position = away;
                game.objectives.tick(map, &mut game.fighters, *time);
                assert!(game.objectives.carries_flag(id));
                *time += 0.25;
                game.fighters.get_mut(id).unwrap().walker.position = home;
                game.objectives.tick(map, &mut game.fighters, *time);
                *time += 0.25;
            };
            for _ in 0..goal {
                capture(&mut game, ally, &mut time, &map);
            }
            game.time = time;
            game.step(&mut map, Command::default(), 1.0 / 120.0);
            assert_eq!(game.team_scores(), Some([goal, 0]));
            assert_eq!(game.fighters[ally].score, 7 * goal);
            assert!(game.finished && !game.player_won_rated_match());
            assert_eq!(frontend.next_ladder_stage(mode, stage, &game), None);

            game.step(
                &mut map,
                Command {
                    restart: true,
                    ..Command::default()
                },
                1.0 / 120.0,
            );
            assert_eq!(game.team_scores(), Some([0, 0]));
            capture(&mut game, 0, &mut time, &map);
            assert!(!game.rated_capture_required());
            for _ in 1..goal {
                capture(&mut game, ally, &mut time, &map);
            }
            game.time = time;
            game.step(&mut map, Command::default(), 1.0 / 120.0);
            assert!(game.player_won_rated_match(), "stage {stage}");
            assert!(settings.record_ladder_win(mode, stage));
            assert_eq!(settings.ladder_progress(mode), stage + 1);
            assert_eq!(
                frontend.next_ladder_stage(mode, stage, &game),
                (stage + 1 < frontend.ladder_len(mode)).then_some(stage + 1),
            );
        }
        assert_eq!(
            (settings.assault_progress, settings.deathmatch_progress),
            (0, 0)
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn assault_tournament_advances_every_stock_stage_and_recovers_after_losses() {
        use crate::{
            assault::Target,
            frontend::{Action, Frontend},
            settings::Settings,
        };
        let path = std::path::Path::new("local/reference-client/Maps/AS-Tutorial.unr");
        let frontend = Frontend::load(path, false);
        let preferences =
            std::env::temp_dir().join(format!("ut99-assault-campaign-{}.ini", std::process::id()));
        let mut settings = Settings {
            assault_team: 1,
            ..Settings::default()
        };
        let dt = 1.0 / 120.0;
        let mut stage = 0;
        let mut cameras = 0;
        loop {
            let mut map = frontend.load_ladder(Mode::Assault, stage).unwrap();
            let mut game = frontend.start_match(
                &map,
                0,
                Action::StartLadder(Mode::Assault, stage),
                &settings,
            );
            assert_eq!(settings.assault_progress, stage);
            assert_eq!(
                frontend.next_ladder_stage(Mode::Assault, stage, &game),
                None
            );
            if stage == 1 {
                game.time = game.assault.as_ref().unwrap().limit;
                game.step(&mut map, Command::default(), dt);
                assert!(game.finished && !game.player_won_assault());
                assert_eq!(game.assault_status(&map).unwrap().half, 1);
                assert_eq!(game.team_scores(), Some([0, 1]));
                assert_eq!(
                    frontend.next_ladder_stage(Mode::Assault, stage, &game),
                    None
                );
                game.step(
                    &mut map,
                    Command {
                        restart: true,
                        ..Command::default()
                    },
                    dt,
                );
                assert!(!game.finished && game.assault_status(&map).unwrap().attacking);
            }
            if stage == 0 {
                let mut at = 3.0;
                let spans = map
                    .assault
                    .as_ref()
                    .unwrap()
                    .tutorial
                    .as_ref()
                    .unwrap()
                    .lessons
                    .iter()
                    .map(|lesson| lesson.audio.duration().floor() + 2.0)
                    .collect::<Vec<_>>();
                for span in spans {
                    game.time = at;
                    game.step(&mut map, Command::default(), dt);
                    at += span;
                }
                game.time = at;
                game.step(&mut map, Command::default(), dt);
                assert!(
                    game.assault
                        .as_ref()
                        .unwrap()
                        .tutorial
                        .as_ref()
                        .unwrap()
                        .ready
                );
            }
            game.time = game.time.max(12.0);
            complete_attack(&mut game, &mut map, 0);
            let captured_at = game
                .assault
                .as_ref()
                .unwrap()
                .completed_at
                .unwrap_or_else(|| panic!("Stage {stage} did not accept its final objective"));
            let data = map.assault.as_ref().unwrap();
            let result_delay = data.result_delay();
            if let Some(expected) = &data.end_camera {
                cameras += 1;
                let actual = game.render_view(&map, 1.0);
                assert!(distance_squared(actual.position, expected.position) < 0.001);
                assert!((actual.yaw - expected.rotation.1).abs() < 0.001);
                assert!((actual.pitch - expected.rotation.0).abs() < 0.001);
            }
            game.time = captured_at + result_delay;
            game.step(&mut map, Command::default(), dt);
            if stage != 0 {
                let round = game.assault.as_ref().unwrap();
                assert_eq!(round.attack_team, 1);
                assert_eq!(round.limit, captured_at);
                assert!(!game.finished);
                if stage == 1 {
                    let attacker = game
                        .fighters
                        .iter()
                        .position(|fighter| fighter.team == Some(1))
                        .unwrap();
                    game.time = 5.0;
                    complete_attack(&mut game, &mut map, attacker);
                    let captured = game.assault.as_ref().unwrap().completed_at.unwrap();
                    game.time = captured + result_delay;
                    game.step(&mut map, Command::default(), dt);
                    assert!(game.finished && !game.player_won_assault());
                    assert_eq!(
                        frontend.next_ladder_stage(Mode::Assault, stage, &game),
                        None
                    );
                    game.step(
                        &mut map,
                        Command {
                            restart: true,
                            ..Command::default()
                        },
                        dt,
                    );
                    game.time = 12.0;
                    complete_attack(&mut game, &mut map, 0);
                    game.time = game.assault.as_ref().unwrap().completed_at.unwrap() + result_delay;
                    game.step(&mut map, Command::default(), dt);
                }
                game.time = game.assault.as_ref().unwrap().limit;
                game.step(&mut map, Command::default(), dt);
            }
            assert!(game.player_won_assault(), "stage {stage}");
            let next = frontend.next_ladder_stage(Mode::Assault, stage, &game);
            assert!(settings.record_ladder_win(Mode::Assault, stage));
            settings.save(&preferences).unwrap();
            settings = Settings::load(&preferences).unwrap();
            assert_eq!(settings.assault_progress, stage + 1);
            assert_eq!(settings.assault_team, 1);
            let Some(next) = next else {
                assert_eq!(
                    settings.assault_progress,
                    frontend.ladder_len(Mode::Assault)
                );
                break;
            };
            assert_eq!(next, settings.assault_progress);
            stage = next;
        }
        assert!(cameras > 0, "stock maps must resolve SpectatorCam actors");
        std::fs::remove_file(preferences).unwrap();

        fn complete_attack(game: &mut Match, map: &mut Map, fighter: usize) {
            let mut objectives = map
                .assault
                .as_ref()
                .unwrap()
                .forts
                .iter()
                .enumerate()
                .map(|(index, fort)| (fort.final_fort, index))
                .collect::<Vec<_>>();
            objectives.sort_unstable();
            for (_, index) in objectives {
                let round = game.assault.as_ref().unwrap();
                if round.completed_at.is_some() {
                    break;
                }
                if !round.active(index) {
                    continue;
                }
                let fort = &map.assault.as_ref().unwrap().forts[index];
                if fort.touch {
                    game.fighters[fighter].walker.position = fort.volume.position;
                    let mut sounds = SoundEvents::default();
                    game.assault.as_mut().unwrap().tick(
                        map,
                        &game.fighters,
                        game.time,
                        &mut sounds,
                    );
                } else {
                    game.damage_objective(map, fighter, Target::Fort(index), u16::MAX, "exploded");
                }
            }
        }
    }

    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn assault_installed_turrets_can_intercept_both_redeemers_and_emit_damage_smoke() {
        for (name, kind, owner) in [
            ("AS-Frigate.unr", ordnance::Kind::GuidedWarhead, 0),
            ("AS-Guardia.unr", ordnance::Kind::Warhead, 1),
        ] {
            let path = std::path::Path::new("local/reference-client/Maps").join(name);
            let bytes = std::fs::read(&path).unwrap();
            let mut data = Map::load(&Package::read(&bytes).unwrap(), Some(&path))
                .unwrap()
                .assault
                .unwrap();
            data.turrets.truncate(1);
            data.turrets[0].yaw = 0.0;
            let minigun = data.turrets[0].minigun;
            data.turrets[0].volume.position = Vec3(0.0, 0.0, if minigun { 30.0 } else { 145.0 });
            let smoke = data
                .turret_smoke
                .as_ref()
                .expect("UT_BlackSmoke from the original package");
            assert_eq!(smoke.variants.len(), 3);
            assert_eq!((smoke.rise, smoke.scale), (70.0, 2.2));
            let (mut map, _) = flight_fixture();
            map.assault = Some(data);
            let cover = map
                .collision
                .add_box(Vec3(125.0, -100.0, 0.0), Vec3(155.0, 100.0, 250.0));
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    mode: Mode::Assault,
                    bots: 1,
                    ..Rules::default()
                },
            );
            let dt = 1.0 / 120.0;
            for blocked in [true, false] {
                if !blocked {
                    map.collision.set_box(
                        cover,
                        Vec3(-220.0, -100.0, 0.0),
                        Vec3(-200.0, 100.0, 250.0),
                    );
                }
                game.restart(&mut map);
                game.fighters[0].walker.position = Vec3(-500.0, 600.0, 39.2);
                game.fighters[1].walker.position = Vec3(-510.0, 620.0, 39.2);
                let launch = Camera {
                    yaw: 0.0,
                    pitch: 0.0,
                    position: Vec3(190.0, 0.0, if minigun { 72.0 } else { 85.0 }),
                };
                game.bolts.push(Bolt {
                    owner,
                    position: launch.position,
                    velocity: Vec3(18.0, 0.0, 0.0),
                    born: 0.0,
                    expires: 9.0,
                    payload: ProjectilePayload {
                        kind,
                        damage: 240,
                        blast: 350.0,
                        gravity: 0.0,
                        rebounds: 0,
                        scale: 1.0,
                    },
                    pilot: (owner == 0).then(|| Pilot::new(&launch)),
                    next_trail: 0.0,
                    gel: None,
                    gel_trigger: None,
                    seeking: None,
                    flight_audio: None,
                });
                let mut sounds = SoundEvents::default();
                for step in 1..=720 {
                    game.time = step as f32 * dt;
                    let Some(bolt) = game.bolts.first_mut() else {
                        break;
                    };
                    bolt.position = bolt.position + bolt.velocity * dt;
                    game.tick_defenses(&map, dt, &mut sounds);
                }
                assert_eq!(game.bolts.is_empty(), !blocked, "{name} blocked={blocked}");
                if !blocked {
                    assert!(
                        game.traces
                            .iter()
                            .any(|trace| trace.explosion.warhead() && !trace.draws_wave())
                    );
                    assert!(game.pilot_index().is_none());
                }
            }
            game.restart(&mut map);
            let mut sounds = SoundEvents::default();
            game.assault.as_mut().unwrap().defenses.damage(0, 1000, 1.0);
            for time in [1.0, 2.5, 3.5, 4.5] {
                game.time = time;
                game.tick_defenses(&map, dt, &mut sounds);
                assert!(game.turret_smoke(&map).next().is_some(), "{name} at {time}");
            }
            game.time = 7.0;
            game.tick_defenses(&map, dt, &mut sounds);
            assert!(game.turret_smoke(&map).next().is_none());
            assert!(!game.assault.as_ref().unwrap().defenses.guns[0].targetable());
            game.time = 17.6;
            game.tick_defenses(&map, dt, &mut sounds);
            assert!(game.assault.as_ref().unwrap().defenses.guns[0].targetable());
        }
    }

    #[test]
    #[ignore = "requires the local reference-client map installation"]
    fn frigate_objective_runs_both_stages_of_the_hydraulic_movers() {
        let path = std::path::Path::new("local/reference-client/Maps/AS-Frigate.unr");
        let bytes = std::fs::read(path).unwrap();
        let package = Package::read(&bytes).unwrap();
        let mut map = Map::load(&package, Some(path)).unwrap();
        let name = |index| package.name(index).unwrap();
        let compressor = map
            .assault
            .as_ref()
            .unwrap()
            .forts
            .iter()
            .position(|fort| fort.event.map(name) == Some("fluid1"))
            .unwrap();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::Assault,
                bots: 0,
                ..Rules::default()
            },
        );
        game.damage_objective(
            &map,
            0,
            crate::assault::Target::Fort(compressor),
            200,
            "shot",
        );
        assert!(map.assault.as_ref().unwrap().relays.iter().any(|relay| {
            name(relay.tag) == "fluid1"
                && matches!(
                    &relay.action,
                    crate::assault::RelayAction::Sound { wave: Some(_), .. }
                )
        }));
        assert!(game.step(&mut map, Command::default(), 1.0 / 60.0).len() > 0);
        for _ in 0..600 {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
        }
        for event in ["fluid1", "fluid2"] {
            assert!(
                map.movers
                    .iter()
                    .any(|mover| mover.tag.map(name) == Some(event)
                        && mover.offset.dot(mover.offset) > 1.0),
                "{event}"
            );
        }
        game.restore_map(&mut map);
        assert!(
            map.movers
                .iter()
                .all(|mover| mover.offset.dot(mover.offset) == 0.0)
        );
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn team_frags_survival_and_objectives_use_the_shared_match() {
        let (mut map, _) = flight_fixture();
        map.start_teams = vec![Some(0), Some(1)];
        let new_match = |map: &Map, mode, bots| {
            Match::new(
                map,
                0,
                Rules {
                    mode,
                    bots,
                    frag_limit: 1,
                    ..Rules::default()
                },
            )
        };
        let mut game = new_match(&map, Mode::TeamDeathmatch, 2);
        let mut sounds = SoundEvents::default();
        game.time = 2.0;
        let hit = |victim| Hit {
            point: None,
            kind: HitKind::Impact,
            victim,
            owner: Some(0),
            bypass_armor: true,
            damage: 100,
            impulse: Vec3::default(),
        };
        game.apply_hit(&map, hit(2), &mut sounds);
        assert_eq!(game.fighters[2].health, 100);
        game.apply_hit(&map, hit(1), &mut sounds);
        assert_eq!(game.fighters[0].stats.kills, 1);
        assert_eq!(game.team_scores(), Some([1, 0]));
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        assert!(game.finished);
        assert_eq!(game.winner(), Some(0));
        assert_eq!(game.hud_state(&map, 1.0).team, Some(0));
        let original = game.player_view(&map);
        game.step(
            &mut map,
            Command {
                look: [0.6, 0.2],
                ..Command::default()
            },
            1.0 / 120.0,
        );
        let turned = game.player_view(&map);
        assert!(distance_squared(turned.position, original.position) > 100.0);
        let subject = game.fighters[0].walker.position + Vec3(0.0, 0.0, 14.0);
        assert!(turned.look_direction().dot(unit(subject - turned.position)) > 0.99);
        assert!(game.finished);

        let mut game = new_match(&map, Mode::LastManStanding, 1);
        game.time = 2.0;
        game.apply_hit(&map, hit(1), &mut sounds);
        assert_eq!(game.lives_left(1), Some(0));
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        assert!(game.finished);
        assert_eq!(game.winner(), Some(0));

        let red = Vec3(0.0, 0.0, 39.2);
        let blue = Vec3(240.0, 0.0, 39.2);
        map.flag_bases = [Some(red), Some(blue)];
        let mut game = new_match(&map, Mode::CaptureTheFlag, 1);
        game.fighters[0].walker.position = blue;
        game.objectives.tick(&map, &mut game.fighters, 1.0);
        assert!(
            distance_squared(
                game.objectives
                    .destination(&map, &game.fighters, 0)
                    .unwrap(),
                red
            ) < 0.01
        );
        game.fighters[0].walker.position = red;
        game.objectives.tick(&map, &mut game.fighters, 1.1);
        assert_eq!(game.team_scores(), Some([1, 0]));
        assert_eq!(game.fighters[0].stats.captures, 1);
        game.restart(&mut map);
        assert_eq!(game.team_scores(), Some([0, 0]));
        assert_eq!(game.fighters[0].stats.captures, 0);
        game.fighters[0].walker.position = blue;
        game.objectives.tick(&map, &mut game.fighters, 1.0);
        game.fighters[0].walker.position = Vec3(160.0, 0.0, 39.2);
        game.fighters[0].health = 0;
        game.objectives.tick(&map, &mut game.fighters, 1.1);
        assert!(
            distance_squared(
                game.objectives
                    .destination(&map, &game.fighters, 1)
                    .unwrap(),
                Vec3(160.0, 0.0, 39.2)
            ) < 0.01
        );
        game.objectives.tick(&map, &mut game.fighters, 26.2);
        assert!(distance_squared(game.objective_markers(&map).nth(1).unwrap().0, blue) < 0.01);

        map.control_points = vec![crate::map::ControlPoint {
            position: red,
            name: "Test point".into(),
            visible: true,
        }];
        let mut game = new_match(&map, Mode::Domination, 1);
        game.objectives.tick(&map, &mut game.fighters, 1.0);
        assert_eq!(game.team_scores(), Some([0, 0]));
        game.objectives.tick(&map, &mut game.fighters, 6.9);
        assert_eq!(game.team_scores(), Some([0, 0]));
        game.objectives.tick(&map, &mut game.fighters, 7.0);
        assert_eq!(game.team_scores(), Some([1, 0]));
        game.fighters[0].walker.position = blue;
        game.fighters[1].walker.position = red;
        game.objectives.tick(&map, &mut game.fighters, 8.0);
        game.objectives.tick(&map, &mut game.fighters, 14.0);
        assert_eq!(game.team_scores(), Some([1, 1]));
        assert_eq!((game.fighters[0].score, game.fighters[1].score), (1, 1));
        assert_eq!(game.fighters[0].stats.points_taken, 1);
        assert_eq!(game.fighters[1].stats.points_taken, 1);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn render_rate_does_not_change_match_steps_or_lose_short_presses() {
        let (mut map, mut game) = flight_fixture();
        let mut baseline = None;
        for hz in [60, 144, 240] {
            game.restart(&mut map);
            let mut clock = Timestep::default();
            game.fighters[0].protected_until = f32::INFINITY;
            for _ in 0..hz {
                clock.advance(
                    &mut game,
                    &mut map,
                    Command {
                        movement: [0.68, -0.12],
                        primary: true,
                        look: [0.52 / hz as f32, 0.0],
                        ..Command::default()
                    },
                    [false; 2],
                    false,
                    1.0 / f64::from(hz),
                );
            }
            let snapshot = (
                game.time,
                game.fighters[0].walker.position,
                game.fighters[0].ammo(),
            );
            if let Some((time, position, ammo)) = baseline {
                assert_eq!(snapshot.0, time);
                assert_eq!(snapshot.2, ammo);
                assert!(
                    distance_squared(snapshot.1, position) < 0.0025,
                    "{hz}Hz diverged"
                );
            } else {
                baseline = Some(snapshot);
            }
        }
        game.restart(&mut map);
        let mut clock = Timestep::default();
        let ammo = game.fighters[0].ammo().unwrap();
        clock.advance(
            &mut game,
            &mut map,
            Command::default(),
            [true, false],
            true,
            1.0 / 240.0,
        );
        assert_eq!(game.time, 0.0);
        clock.advance(
            &mut game,
            &mut map,
            Command::default(),
            [false; 2],
            false,
            1.0 / 240.0,
        );
        assert_eq!(game.fighters[0].ammo(), Some(ammo - 1));
        assert!(game.fighters[0].walker.velocity().2 > 0.0);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn nearest_eligible_fighter_gets_a_contested_pickup() {
        let (mut map, _) = flight_fixture();
        map.props.push(crate::props::Prop {
            tag: None,
            faces: Vec::new(),
            position: Vec3(75.0, 0.0, 39.2),
            radius: 20.0,
            pickup_radius: 30.0,
            pickup_height: 25.0,
            item: Some(Item::Health(20, 100)),
            visible: true,
            pickup_sound: None,
            respawn_time: Some(0.5),
            cinematic: None,
            sky_zone: None,
            rotation: Vec3::default(),
            rotation_rate: Vec3::default(),
            ambient_glow: 0.0,
            scale_glow: 1.0,
        });
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        for (id, x) in [(0, 44.0), (1, 82.0)] {
            game.fighters[id].walker = Walker::spawn(&map.collision, Vec3(x, 0.0, 39.2));
            game.fighters[id].health = 80;
        }
        let mut sounds = SoundEvents::default();
        game.collect(&mut map, &mut sounds);
        assert_eq!(
            (game.fighters[0].health, game.fighters[1].health),
            (80, 100)
        );
        assert!(!map.props[0].visible);
        game.time = 0.6;
        game.collect(&mut map, &mut sounds);
        assert_eq!(
            (game.fighters[0].health, game.fighters[1].health),
            (100, 100)
        );
        assert!(!map.props[0].visible);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn drowning_ignores_armor_while_shallow_hazard_damage_uses_it() {
        let (mut map, mut game) = flight_fixture();
        game.fighters[0].protected_until = f32::INFINITY;
        let belt = super::super::ArmorKind::Belt;
        assert!(belt.pickup(&mut game.fighters[0].armor).is_some());
        map.collision.regions.level.water = true;
        map.collision.profile.underwater_time = 0.12;
        for _ in 0..16 {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
        }
        assert_eq!(
            (game.fighters[0].health, game.fighters[0].armor()),
            (95, 150)
        );
        map.collision.regions.level.water = false;
        map.collision.regions.zones = vec![crate::movement::Zone {
            pain: true,
            water: true,
            damage_per_second: 20,
            ..crate::movement::Zone::default()
        }];
        map.collision.regions.nodes = vec![crate::movement::RegionNode {
            plane: crate::collision::Plane {
                normal: Vec3(0.0, 0.0, 1.0),
                distance: 20.0,
            },
            children: [-1, -1],
            zones: [0, -1],
        }];
        for _ in 0..10 {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
        }
        assert_eq!(
            (game.fighters[0].health, game.fighters[0].armor()),
            (95, 142)
        );
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn standard_bot_sidesteps_on_the_ground_and_has_recovery_between_threats() {
        let (mut map, mut game) = flight_fixture();
        game.fighters[0].protected_until = f32::INFINITY;
        game.fighters[1].yaw = std::f32::consts::PI;
        let start = game.fighters[1].walker.position;
        let payload = ProjectilePayload {
            kind: ordnance::Kind::Pulse,
            damage: 70,
            blast: 0.0,
            gravity: 0.0,
            rebounds: 0,
            scale: 1.0,
        };
        let bolt_start = start - Vec3(150.0, 0.0, 0.0);
        game.time = 1.0;
        game.bolts.push(Bolt {
            owner: 0,
            position: bolt_start,
            velocity: Vec3(700.0, 0.0, 0.0),
            expires: 3.0,
            born: 0.65,
            payload,
            pilot: None,
            next_trail: 0.0,
            gel: None,
            gel_trigger: None,
            flight_audio: None,
            seeking: None,
        });
        let dt = 1.0 / 120.0;
        let first = game.bot_command(&map, 1, dt);
        assert!(game.fighters[1].bot.evasion.is_some());
        let recover = game.fighters[1].bot.evade_again_at;
        assert!(recover >= game.time + 2.7 && first.dodge.is_none() && !first.jump);
        assert!(first.movement[0].hypot(first.movement[1]) <= 0.53);

        game.time = 1.35;
        game.bot_command(&map, 1, dt);
        assert_eq!(
            game.fighters[1].bot.evade_again_at, recover,
            "repeated fire must not trigger another sidestep during recovery"
        );
        assert!(game.fighters[1].walker.grounded);

        let hard = Difficulty::Hard.combat();
        assert!(
            !game.evade_direction(&map, 1, &hard).unwrap().1,
            "plasma is answered on foot even on Hard"
        );
        game.bolts[0].payload.blast = 200.0;
        assert!(
            game.evade_direction(&map, 1, &hard).unwrap().1,
            "a visible rocket can justify a dodge on Hard"
        );
        let wall = start - Vec3(95.0, 0.0, 0.0);
        map.collision
            .add_box(wall - Vec3(7.0, 95.0, 50.0), wall + Vec3(7.0, 95.0, 70.0));
        assert!(game.evade_direction(&map, 1, &hard).is_none());
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn piloting_shifts_input_and_camera_until_an_armed_manual_detonation() {
        let (mut map, mut game) = flight_fixture();
        game.fighters[0].protected_until = f32::INFINITY;
        let dt = 1.0 / 60.0;
        let ammo = game.fighters[0].ammo().unwrap();
        let launch = Command {
            alternate: true,
            ..Command::default()
        };
        game.step(&mut map, launch, dt);
        assert!(game.guidance_left().is_some());
        let guided = map.arsenal[&Weapon::Redeemer].guided_hud[0]
            .as_ref()
            .unwrap();
        let texture = std::ptr::from_ref(guided.image(0.0)) as usize;
        let mut frame = crate::render::Frame::hardware(&map);
        frame.draw_deathmatch(&map, &game.player_view(&map), &game, 90.0, 1.0, false);
        assert!(
            frame.commands.unwrap().passes[4]
                .batches()
                .any(|(material, _)| material.texture == texture)
        );
        assert_eq!(game.fighters[0].ammo(), Some(ammo - 1));
        let old_body = game.fighters[0].walker.position;
        let old_bot = game.fighters[1].walker.position;
        for _ in 0..16 {
            game.step(
                &mut map,
                Command {
                    look: [0.035, 0.0],
                    movement: [1.0, 0.0],
                    jump: true,
                    ..launch
                },
                dt,
            );
        }
        assert!(distance_squared(game.fighters[0].walker.position, old_body) < 1.0);
        assert!(distance_squared(game.fighters[1].walker.position, old_bot) > 10.0);
        assert!(game.player_view(&map).yaw > 0.05);
        assert!(game.guided_roll().abs() > 0.005);
        assert!(distance_squared(game.player_view(&map).position, old_body) > 5_000.0);
        assert_eq!(
            game.bolts().count(),
            0,
            "hide only the player's guided projectile"
        );

        game.step(&mut map, Command::default(), dt);
        let detonate = Command {
            primary: true,
            ..Command::default()
        };
        game.step(&mut map, detonate, dt);
        assert!(
            game.guidance_left().is_some(),
            "manual detonation is not armed during the first second"
        );
        while game.time < 1.03 {
            game.step(&mut map, Command::default(), dt);
        }
        game.step(&mut map, detonate, dt);
        assert!(game.guidance_left().is_none() && game.bolts.is_empty());
        assert!(game.guidance_lost_until > game.time);
        assert!(!game.traces.is_empty());
        assert!(
            distance_squared(
                game.player_view(&map).position,
                game.fighters[0].camera(&map).position
            ) < 0.01
        );
        game.fighters[0].ready_at = 0.0;
        game.step(&mut map, detonate, dt);
        assert!(
            game.bolts.is_empty(),
            "the detonation press must not fire another shot"
        );
        game.step(&mut map, Command::default(), dt);
        game.step(&mut map, detonate, dt);
        assert_eq!(game.bolts.len(), 1);
        assert!(game.bolts[0].pilot.is_none());
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn guidance_ends_on_impact_interception_expiry_and_owner_death() {
        let (mut map, mut game) = flight_fixture();
        let dt = 1.0 / 60.0;
        let launch = Command {
            alternate: true,
            ..Command::default()
        };
        for cause in ["expiry", "death", "interception", "wall"] {
            game.restart(&mut map);
            let owner = &mut game.fighters[0];
            owner.inventory.grant_weapon(&map.arsenal, Weapon::Redeemer);
            owner.weapon = Weapon::Redeemer;
            game.step(&mut map, launch, dt);
            assert!(game.guidance_left().is_some());
            let mut sounds = SoundEvents::default();
            match cause {
                "expiry" => {
                    game.bolts[0].expires = game.time;
                    game.step(&mut map, Command::default(), dt);
                    assert!(game.bolts.is_empty());
                }
                "death" => {
                    game.fighters[0].protected_until = 0.0;
                    game.apply_hit(
                        &map,
                        Hit {
                            point: None,
                            kind: HitKind::Impact,
                            bypass_armor: false,
                            victim: 0,
                            owner: Some(1),
                            damage: 1000,
                            impulse: Vec3::default(),
                        },
                        &mut sounds,
                    );
                    assert_eq!(game.fighters[1].score, 1);
                    assert_eq!(game.bolts[0].owner, 0);
                    assert!(game.bolts[0].pilot.is_none());
                }
                "interception" => {
                    let bot = &mut game.fighters[1];
                    bot.inventory.grant_weapon(&map.arsenal, Weapon::Shock);
                    bot.weapon = Weapon::Shock;
                    bot.yaw = std::f32::consts::PI;
                    let eye = bot.camera(&map).position;
                    game.bolts[0].position = eye - Vec3(190.0, 0.0, 0.0);
                    game.fire(
                        &map,
                        1,
                        Command {
                            primary: true,
                            ..Command::default()
                        },
                        &mut Vec::new(),
                        &mut sounds,
                    );
                    assert!(game.bolts.is_empty());
                    assert!(!game.traces.is_empty());
                    assert!(game.traces.iter().all(|trace| !trace.draws_wave()));
                }
                "wall" => {
                    map.collision
                        .add_box(Vec3(122.0, -90.0, 0.0), Vec3(194.0, 90.0, 145.0));
                    for _ in 0..60 {
                        game.step(&mut map, launch, dt);
                        if game.guidance_left().is_none() {
                            break;
                        }
                    }
                    assert!(game.bolts.is_empty());
                    assert!(!game.traces.is_empty());
                }
                _ => unreachable!(),
            }
            assert!(game.guidance_left().is_none(), "{cause}");
            let expected = game
                .death_camera(&map, 1.0)
                .unwrap_or_else(|| game.fighters[0].camera(&map));
            assert!(distance_squared(game.player_view(&map).position, expected.position) < 0.01);
        }
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn redeemer_wave_hits_each_exposed_fighter_once_and_plays_both_phases() {
        let (mut map, _) = flight_fixture();
        map.collision
            .add_box(Vec3(-135.0, 265.0, 0.0), Vec3(135.0, 280.0, 180.0));
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 2,
                ..Rules::default()
            },
        );
        for (id, point) in [
            Vec3(-860.0, 0.0, 39.2),
            Vec3(550.0, 0.0, 39.2),
            Vec3(0.0, 550.0, 39.2),
        ]
        .into_iter()
        .enumerate()
        {
            game.fighters[id].walker = Walker::spawn(&map.collision, point);
        }
        let kind = ordnance::Kind::Warhead;
        let art = &map.ordnance[kind as usize];
        let sound = art.sound.as_ref().unwrap();
        game.time = 3.0;
        let mut hits = Vec::new();
        let mut sounds = SoundEvents::default();
        game.detonate(
            &map,
            vec![Detonation {
                position: Vec3(0.0, 0.0, 48.0),
                owner: 0,
                payload: ProjectilePayload {
                    kind,
                    damage: 220,
                    blast: 460.0,
                    gravity: 0.0,
                    rebounds: 0,
                    scale: 1.0,
                },
                wave_offset: Some(Vec3(0.0, 0.0, 16.0)),
            }],
            &mut hits,
            &mut sounds,
        );
        assert!(hits.is_empty());
        assert!(game.traces[0].draws_wave());
        assert_eq!(
            sounds
                .waves()
                .filter(|wave| std::sync::Arc::ptr_eq(wave, sound))
                .count(),
            1
        );
        game.time = 3.51;
        game.advance_warhead_waves(&map, 0.02, &mut hits, &mut sounds);
        assert!(hits.is_empty());
        assert_eq!(
            sounds
                .waves()
                .filter(|wave| std::sync::Arc::ptr_eq(wave, sound))
                .count(),
            2
        );
        let mut sprites = 0;
        let mut meshes = 0;
        art.warhead_wave_visuals(game.traces[0].start, 0.55, |visual| match visual {
            ordnance::Visual::Sprite(..) => sprites += 1,
            ordnance::Visual::Mesh(..) => meshes += 1,
        });
        assert_eq!((sprites, meshes), (2, 1));
        game.time = 4.13;
        game.advance_warhead_waves(&map, 0.02, &mut hits, &mut sounds);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].victim, hits[0].owner), (1, Some(0)));
        game.time += 0.02;
        game.advance_warhead_waves(&map, 0.02, &mut hits, &mut sounds);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn an_incoming_projectile_can_shoot_down_a_smoking_redeemer_unless_blocked() {
        let (mut map, mut game) = flight_fixture();
        let dt = 0.18;
        for cover in [false, true] {
            game.restart(&mut map);
            game.time = 1.0;
            let warhead = ProjectilePayload {
                kind: ordnance::Kind::Warhead,
                damage: 220,
                blast: 460.0,
                gravity: 0.0,
                rebounds: 0,
                scale: 1.0,
            };
            let plasma = ProjectilePayload {
                kind: ordnance::Kind::Pulse,
                damage: 20,
                blast: 0.0,
                ..warhead
            };
            for (owner, x, speed, payload) in
                [(1, 160.0, -100.0, warhead), (0, 16.0, 850.0, plasma)]
            {
                game.bolts.push(Bolt {
                    owner,
                    position: Vec3(x, 0.0, 65.0),
                    velocity: Vec3(speed, 0.0, 0.0),
                    payload,
                    born: 0.4,
                    expires: 4.0,
                    pilot: None,
                    next_trail: 0.7,
                    gel: None,
                    gel_trigger: None,
                    flight_audio: None,
                    seeking: None,
                });
            }
            if cover {
                map.collision
                    .add_box(Vec3(75.0, -120.0, 0.0), Vec3(84.0, 120.0, 170.0));
            }
            let mut hits = Vec::new();
            let mut sounds = SoundEvents::default();
            game.move_bolts(&map, 0.001, &mut hits, &mut sounds);
            let mut puffs = 0;
            game.warhead_smoke
                .visuals(&map.ordnance, game.time, |_| puffs += 1);
            assert!(puffs > 0);
            game.move_bolts(&map, dt, &mut hits, &mut sounds);
            assert_eq!(
                game.bolts.iter().any(|bolt| bolt.payload.kind.warhead()),
                cover
            );
            assert_eq!(
                game.traces.iter().any(|trace| trace.explosion.warhead()),
                !cover
            );
            assert!(game.traces.iter().all(|trace| !trace.draws_wave()));
        }
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn shock_combo_credits_beam_shooter_when_the_other_fighter_launched_the_bolt() {
        let (map, mut game) = flight_fixture();
        game.time = 2.0;
        for (id, x) in [(0, 0.0), (1, 160.0)] {
            let fighter = &mut game.fighters[id];
            fighter.walker = Walker::spawn(&map.collision, Vec3(x, 0.0, 39.2));
            fighter.yaw = 0.0;
            fighter.inventory.grant_weapon(&map.arsenal, Weapon::Shock);
            fighter.weapon = Weapon::Shock;
        }
        let ammo = game.fighters[0].ammo().unwrap();
        let mut hits = Vec::new();
        let mut sounds = SoundEvents::default();
        game.fire(
            &map,
            1,
            Command {
                alternate: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert_eq!(game.shock.incoming(1000.0).next().unwrap().0, 1);
        game.fighters[1].walker.position = Vec3(190.0, 65.0, 39.2);
        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert!(game.shock.incoming(1000.0).next().is_none());
        assert_eq!(game.fighters[0].ammo(), Some(ammo - 3));
        let assets = shock::assets(&map).unwrap();
        assert!(
            sounds
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, assets.combo_sound.as_ref().unwrap()))
        );
        let mut visuals = 0;
        game.shock
            .visuals(assets, game.time + 0.05, |point, _| point, |_| visuals += 1);
        assert!(visuals > 1);
        for hit in hits {
            game.apply_hit(&map, hit, &mut sounds);
        }
        assert_eq!(game.fighters[1].health, 0);
        assert_eq!(game.fighters[0].score, 1);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn flak_launches_flying_chunks_and_shell_spawns_wall_fragments() {
        let (mut map, mut game) = flight_fixture();
        map.collision
            .add_box(Vec3(120.0, -140.0, 0.0), Vec3(138.0, 140.0, 200.0));
        game.time = 2.0;
        let fighter = &mut game.fighters[0];
        fighter.inventory.grant_weapon(&map.arsenal, Weapon::Flak);
        fighter.weapon = Weapon::Flak;
        let ammo = fighter.ammo().unwrap();
        let mut hits = Vec::new();
        let mut sounds = SoundEvents::default();
        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert!(
            hits.is_empty(),
            "launch must not already deal damage along the flight path"
        );
        assert_eq!(game.bolts.len(), 8);
        assert!(
            game.bolts
                .iter()
                .all(|bolt| bolt.payload.kind == ordnance::Kind::Chunk && bolt.velocity.0 > 0.0)
        );
        game.time += 0.07;
        game.move_bolts(&map, 0.07, &mut hits, &mut sounds);
        assert_eq!(game.bolts.len(), 8);
        assert!(game.bolts.iter().all(|bolt| bolt.velocity.0 < 0.0
            && bolt.payload.rebounds == ordnance::FLAK_CHUNK_REBOUNDS - 1));

        game.bolts.clear();
        game.time = 4.0;
        game.fire(
            &map,
            0,
            Command {
                alternate: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert_eq!(game.bolts.len(), 1);
        game.time += 0.15;
        game.move_bolts(&map, 0.15, &mut hits, &mut sounds);
        assert_eq!(game.fighters[0].ammo(), Some(ammo - 2));
        assert_eq!(game.bolts.len(), 5);
        assert!(game.bolts.iter().all(|bolt| bolt.owner == 0
            && bolt.payload.kind == ordnance::Kind::Chunk
            && bolt.velocity.0 < 0.0));
        assert!(
            game.traces
                .iter()
                .any(|trace| trace.explosion == ordnance::Kind::FlakShell)
        );
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn pulse_in_match_uses_shared_beam_geometry_animation_and_audio_loop() {
        let (map, mut game) = flight_fixture();
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        let fighter = &mut game.fighters[0];
        fighter.inventory.grant_weapon(&map.arsenal, Weapon::Pulse);
        fighter.weapon = Weapon::Pulse;
        game.time = 1.0;
        let before = fighter.ammo().unwrap();
        let held = Command {
            alternate: true,
            ..Command::default()
        };
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        let art = &map.arsenal[&Weapon::Pulse];
        let fighter = &game.fighters[0];
        let beam = game.pulse_beams(&map, None).next().unwrap();
        let expected = PulseBeam::trace(&map, &fighter.camera(&map), game.time);
        assert!(distance_squared(beam.start, expected.start) < 0.001);
        assert!(distance_squared(beam.end, expected.end) < 0.001);
        assert_eq!(fighter.ammo(), Some(before - 1));
        assert!(game.traces.is_empty());
        assert!(std::sync::Arc::ptr_eq(
            game.weapon_loop(&map).unwrap(),
            art.alternate.as_ref().unwrap()
        ));
        let pose = fighter.weapon_pose(art, game.time);
        assert!(std::ptr::eq(
            pose.current,
            art.attack_start.frames[0].as_slice()
        ));
        game.time += 0.12;
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert_eq!(game.fighters[0].ammo(), Some(before - 1));
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert!(game.weapon_loop(&map).is_none());
        assert!(game.pulse_beams(&map, None).next().is_none());
        assert!(std::ptr::eq(
            game.fighters[0].weapon_pose(art, game.time).current,
            art.attack_end.frames[0].as_slice()
        ));

        game.fighters[1].walker.position = Vec3(255.0, 14.0, 39.2);
        game.fighters[0].pulse = Some((true, game.time));
        for _ in 0..120 {
            game.time += 1.0 / 120.0;
            game.update_beam_damage(&map, 1.0 / 120.0, &mut hits);
        }
        game.fighters[0].pulse = None;
        game.update_beam_damage(&map, 1.0 / 120.0, &mut hits);
        let damage = hits
            .iter()
            .filter(|hit| hit.victim == 1)
            .map(|hit| hit.damage)
            .sum::<u16>();
        assert!(
            (76..=80).contains(&damage),
            "one second of contact plus the initial hit gave {damage}"
        );
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn minigun_stops_its_loop_and_plays_wind_down_once_in_both_fire_modes() {
        let (mut map, mut game) = flight_fixture();
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        for (id, alternate) in [(0, false), (1, true)] {
            game.restart(&mut map);
            let fighter = &mut game.fighters[id];
            fighter
                .inventory
                .grant_weapon(&map.arsenal, Weapon::Minigun);
            fighter.weapon = Weapon::Minigun;
            game.time = 2.0;
            game.fire(
                &map,
                id,
                Command {
                    primary: !alternate,
                    alternate,
                    ..Command::default()
                },
                &mut hits,
                &mut sounds,
            );
            assert!(fighter_loop(&game.fighters[id], &map).is_some());
            sounds.clear();
            game.time += 0.01;
            game.fire(&map, id, Command::default(), &mut hits, &mut sounds);
            game.fire(&map, id, Command::default(), &mut hits, &mut sounds);
            let art = &map.arsenal[&Weapon::Minigun];
            let tail = art.load_sound.as_ref().unwrap();
            assert_eq!(
                sounds
                    .waves()
                    .filter(|wave| std::sync::Arc::ptr_eq(wave, tail))
                    .count(),
                1
            );
            assert_eq!(sounds.position_of(tail).is_some(), id != 0);
            assert!(fighter_loop(&game.fighters[id], &map).is_none());
            assert!(std::ptr::eq(
                game.fighters[id].weapon_pose(art, game.time).current,
                art.attack_end.frames[0].as_slice()
            ));
        }
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn rocket_releases_a_spread_and_does_not_rearm_until_the_trigger_is_released() {
        let map = arena();
        let mut game = Match::new(&map, 6, Rules::default());
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        let held = Command {
            primary: true,
            ..Command::default()
        };
        let fighter = &mut game.fighters[0];
        fighter.inventory.grant_weapon(&map.arsenal, Weapon::Rocket);
        fighter
            .inventory
            .grant_ammo(&map.arsenal, Weapon::Rocket, 20);
        fighter.weapon = Weapon::Rocket;
        let starting_ammo = fighter.ammo().unwrap();
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        let art = &map.arsenal[&Weapon::Rocket];
        let rocket = art.rocket.as_ref().unwrap();
        assert!(
            sounds
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, rocket.rotate_sound.as_ref().unwrap()))
        );
        assert!(std::ptr::eq(
            game.fighters[0].weapon_pose(art, game.time).current,
            rocket.rotations[0].frames[0].as_slice()
        ));
        let three_rockets = RocketAnimations::load_time(Some(rocket), 3);
        assert!(three_rockets > 0.74);
        game.time = three_rockets - 0.001;
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert_eq!(
            game.fighters[0].charge_status(&map, game.time).unwrap().0,
            2
        );
        game.time = three_rockets + 0.001;
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert!(game.bolts.is_empty());
        assert_eq!(game.fighters[0].ammo(), Some(starting_ammo));
        assert_eq!(
            game.fighters[0].charge_status(&map, game.time).unwrap().0,
            3
        );
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert_eq!(game.bolts.len(), 3);
        assert!(std::ptr::eq(
            game.fighters[0].weapon_pose(art, game.time).current,
            rocket.fires[2].frames[0].as_slice()
        ));
        assert!(game.bolts.iter().all(|bolt| bolt.owner == 0));
        let spread = game.bolts[0].velocity - game.bolts[2].velocity;
        assert!(spread.dot(spread) > 500.0);
        assert_eq!(game.fighters[0].ammo(), Some(starting_ammo - 3));

        game.time = game.fighters[0].ready_at + 0.01;
        let remainder = game.fighters[0].ammo().unwrap() - 2;
        assert!(game.fighters[0].inventory.spend(Weapon::Rocket, remainder));
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        game.time += RocketAnimations::load_time(Some(rocket), 2) + 0.001;
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert_eq!(game.bolts.len(), 5);
        assert_eq!(game.fighters[0].ammo(), Some(0));
        game.fighters[0]
            .inventory
            .grant_ammo(&map.arsenal, Weapon::Rocket, 4);
        game.time = game.fighters[0].ready_at + 0.01;
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert!(game.fighters[0].charge.is_none());
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert!(game.fighters[0].charge.is_some());
        game.fighters[0]
            .inventory
            .grant_ammo(&map.arsenal, Weapon::Rocket, 2);
        game.time +=
            RocketAnimations::load_time(Some(rocket), super::super::ROCKET_CAPACITY) - 0.001;
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert_eq!(
            game.fighters[0].charge_status(&map, game.time).unwrap().0,
            5
        );
        game.time += 0.002;
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        assert_eq!(game.bolts.len(), 11);
        assert_eq!(game.fighters[0].ammo(), Some(0));
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn rocket_uses_loaded_damage_and_walls_cover_fighters_from_the_blast() {
        let (mut map, mut game) = flight_fixture();
        game.time = 2.0;
        let player = &mut game.fighters[0];
        player.inventory.grant_weapon(&map.arsenal, Weapon::Rocket);
        player.weapon = Weapon::Rocket;
        let mut hits = Vec::new();
        let mut sounds = SoundEvents::default();
        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        game.time += 0.01;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        let payload = game.bolts.pop().unwrap().payload;
        assert_eq!((payload.damage, payload.blast), (75, 220.0));
        let center = game.fighters[1].walker.position;
        let position = center - Vec3(PLAYER_RADIUS + 22.0, 0.0, 0.0);
        let explosion = || {
            vec![Detonation {
                position,
                owner: 0,
                payload,
                wave_offset: None,
            }]
        };
        game.detonate(&map, explosion(), &mut hits, &mut sounds);
        assert_eq!(hits.iter().find(|hit| hit.victim == 1).unwrap().damage, 67);
        hits.clear();
        let wall = center - Vec3(26.0, 0.0, 0.0);
        map.collision
            .add_box(wall - Vec3(2.0, 90.0, 35.0), wall + Vec3(2.0, 90.0, 60.0));
        game.detonate(&map, explosion(), &mut hits, &mut sounds);
        assert!(hits.iter().all(|hit| hit.victim != 1));
        let (damage, _) = ordnance::direct_damage(
            ordnance::Kind::Razor,
            Vec3(1000.0, 0.0, 0.0),
            center + Vec3(0.0, 0.0, 30.0),
            center,
            30,
            15000.0,
        );
        assert_eq!(damage, 105);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn rocket_smoke_uses_loaded_trail_art_and_stops_in_water_and_after_expiry() {
        let (mut map, mut game) = flight_fixture();
        game.time = 2.0;
        let fighter = &mut game.fighters[0];
        fighter.inventory.grant_weapon(&map.arsenal, Weapon::Rocket);
        fighter.weapon = Weapon::Rocket;
        let mut hits = Vec::new();
        let mut sounds = SoundEvents::default();
        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        game.time += 0.01;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        let launch_speed = game.bolts[0].velocity.dot(game.bolts[0].velocity).sqrt();
        game.move_bolts(&map, 0.02, &mut hits, &mut sounds);
        assert!(game.bolts[0].velocity.dot(game.bolts[0].velocity).sqrt() > launch_speed);
        let trail = map.ordnance[ordnance::Kind::Rocket as usize]
            .trail
            .as_ref()
            .unwrap();
        let mut count = 0;
        game.rocket_trails
            .visuals(&map.ordnance, game.time, |visual| {
                let ordnance::Visual::Sprite(_, image, scale, glow) = visual else {
                    panic!("rocket trail must be a sprite");
                };
                assert!(std::ptr::eq(image, trail.image_once(0.0)));
                assert_eq!((scale, glow), (0.5, 1.0));
                count += 1;
            });
        assert_eq!(count, 1);
        let flight = game
            .world_loops(&map)
            .next()
            .expect("loaded rocket flight loop");
        assert!(matches!(flight.id, LoopId::Rocket(_)) && flight.radius > 0.0);
        let first_audio_position = flight.position;
        game.time += 0.18;
        game.move_bolts(&map, 0.02, &mut hits, &mut sounds);
        assert!(
            distance_squared(
                first_audio_position,
                game.world_loops(&map).next().unwrap().position
            ) > 1.0
        );
        let mut smoke = 0;
        game.rocket_trails
            .visuals(&map.ordnance, game.time, |visual| {
                if let ordnance::Visual::Sprite(_, _, 2.0, _) = visual {
                    smoke += 1;
                }
            });
        assert_eq!(smoke, 1);
        map.collision.regions.level.water = true;
        game.time += 0.06;
        game.move_bolts(&map, 0.02, &mut hits, &mut sounds);
        let mut visible = 0;
        game.rocket_trails
            .visuals(&map.ordnance, game.time, |_| visible += 1);
        assert_eq!(visible, 2, "only the existing flare and smoke remain");
        game.time += 1.5;
        game.move_bolts(&map, 0.02, &mut hits, &mut sounds);
        game.rocket_trails
            .visuals(&map.ordnance, game.time, |_| panic!("expired rocket smoke"));
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn blood_and_view_flash_follow_actual_hit_damage() {
        let (mut map, mut game) = flight_fixture();
        game.time = 2.0;
        let mut sounds = SoundEvents::default();
        map.faces.clear();
        game.fighters[1].walker.position = Vec3(165.0, 0.0, 39.2);
        game.fighters[1].yaw = std::f32::consts::PI;
        game.fighters[1].body_yaw = std::f32::consts::PI;
        game.fighters[1].snapshot_body();
        game.fighters[0].weapon = Weapon::Shock;
        let impact = game.fighters[1].walker.position + Vec3(-PLAYER_RADIUS, 0.0, 8.0);
        let hit = Hit {
            point: Some(impact),
            kind: HitKind::Shot,
            owner: Some(0),
            victim: 1,
            damage: 20,
            bypass_armor: false,
            impulse: Vec3(12.0, 0.0, 0.0),
        };
        assert!(!map.blood.frames.is_empty() && !map.blood.drops.is_empty());
        assert!(map.blood.puff.is_some() && !map.blood.splats.is_empty());
        game.fighters[1].armor[0] = 15;
        game.apply_hit(&map, hit, &mut sounds);
        assert_eq!(game.fighters[1].health, 95);
        assert_eq!(game.fighters[1].armor[0], 0);
        assert_eq!(game.blood_hits.len(), 1);
        assert!(game.blood_hits[0].origin.0 < impact.0);
        assert_eq!(game.damage_flash.view().0, 1.0);
        game.time += 0.085;
        let camera = Camera {
            position: Vec3(10.0, -45.0, 61.0),
            yaw: 0.28,
            pitch: -0.06,
        };
        let mut frame = crate::render::Frame::new();
        frame.draw_deathmatch(&map, &camera, &game, 65.0, 1.0, false);
        let with_blood = frame.pixels.clone();
        game.blood_hits.clear();
        frame.draw_deathmatch(&map, &camera, &game, 65.0, 1.0, false);
        assert_ne!(with_blood, frame.pixels);

        game.apply_hit(
            &map,
            Hit {
                victim: 0,
                owner: Some(1),
                point: None,
                damage: 40,
                ..hit
            },
            &mut sounds,
        );
        game.damage_flash.advance(0.05);
        let (gain, fog) = game.damage_flash.view();
        assert_eq!(gain, 1.0);
        assert!((fog.0 - 0.53).abs() < 0.001 && fog.0 > fog.1 * 5.0);
        let neutral = frame.pixels[20 * frame.width + 20];
        frame.draw_deathmatch(&map, &camera, &game, 65.0, 1.0, false);
        let flashed = frame.pixels[20 * frame.width + 20];
        assert!((flashed >> 16) > (neutral >> 16));
        for _ in 0..80 {
            game.damage_flash.advance(0.05);
        }
        let (gain, fog) = game.damage_flash.view();
        assert_eq!(gain, 1.0);
        assert_eq!(fog.dot(fog), 0.0);
        game.damage_flash.hit(60, FlashKind::Damage);
        game.damage_flash.advance(0.05);
        let (gain, fog) = game.damage_flash.view();
        assert!((gain - 0.86).abs() < 0.001);
        assert!(fog.0 > fog.1);
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn held_nonstarter_weapon_drops_once_with_remaining_ammo() {
        let (mut map, _) = flight_fixture();
        let mut deck = arena();
        let index = deck
            .props
            .iter()
            .position(|prop| matches!(prop.item, Some(Item::Gun(Weapon::Rocket))))
            .unwrap();
        map.props.push(deck.props.swap_remove(index));
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        game.time = 2.0;
        let bot = &mut game.fighters[1];
        bot.inventory.grant_weapon(&map.arsenal, Weapon::Rocket);
        bot.weapon = Weapon::Rocket;
        let before = bot.inventory.ammo(Weapon::Rocket);
        let ammo = before.min(3);
        assert!(bot.inventory.spend(Weapon::Rocket, before - ammo));
        let enforcer = DroppedWeapon::from_fighter(&map, &game.fighters[0], game.time).unwrap();
        assert_eq!(enforcer.weapon, Weapon::Enforcer);
        assert!(!enforcer.template(&map).unwrap().faces.is_empty());
        game.fighters[0].weapon = Weapon::Hammer;
        assert!(DroppedWeapon::from_fighter(&map, &game.fighters[0], game.time).is_none());
        let kill = || Hit {
            point: None,
            kind: HitKind::Impact,
            owner: Some(0),
            victim: 1,
            damage: 200,
            bypass_armor: false,
            impulse: Vec3::default(),
        };
        let mut sounds = SoundEvents::default();
        game.apply_hit(&map, kill(), &mut sounds);
        game.apply_hit(&map, kill(), &mut sounds);
        assert_eq!(game.drops.len(), 1);
        assert_eq!(game.drops[0].ammo, ammo);
        game.fighters[0].walker.position = game.drops[0].position;
        game.update_drops(&map, 0.0, &mut sounds);
        assert_eq!(game.drops.len(), 1);
        game.time += 0.2;
        game.update_drops(&map, 0.0, &mut sounds);
        assert!(game.drops.is_empty());
        assert!(game.fighters[0].inventory.owns(Weapon::Rocket));
        assert_eq!(game.fighters[0].inventory.ammo(Weapon::Rocket), ammo);
        map.props[0].visible = false;
        game.restore_map(&mut map);
        assert!(map.props[0].visible);
    }

    #[test]
    #[ignore = "requires the local GOTY weapon, font and shadow packages"]
    fn bot_enforcer_pickup_arms_both_hands_and_uses_one_ammo_pool() {
        let (mut map, mut game) = flight_fixture();
        assert!(map.props.is_empty());
        assert!(map.shadows.iter().all(Option::is_some));
        assert!(!map.scene_lights.is_empty());
        assert!(map.hud.announcement_font(1920, false).is_some());
        let art = &map.arsenal[&Weapon::Enforcer];
        let left = art.enforcer_offhand.as_deref().unwrap();
        for (asset, side) in [(art, 1.0), (left, -1.0)] {
            let pose = asset.primary_motion.sample(0.0).unwrap();
            assert!(asset.muzzle_position(pose).unwrap().1 * side > 0.0);
            assert!(!asset.alternate_motion.frames.is_empty());
        }

        let mut hits = Vec::new();
        let mut sounds = SoundEvents::default();
        game.time = 2.0;
        game.fighters[0].weapon = Weapon::Enforcer;
        game.fighters[1].weapon = Weapon::Enforcer;
        let initial = game.fighters[0].inventory.ammo(Weapon::Enforcer);
        game.apply_hit(
            &map,
            Hit {
                point: None,
                owner: Some(0),
                victim: 1,
                kind: HitKind::Shot,
                damage: 200,
                bypass_armor: true,
                impulse: Vec3::default(),
            },
            &mut sounds,
        );
        assert_eq!(game.drops.len(), 1);
        game.time += 0.2;
        game.fighters[0].walker.position = game.drops[0].position;
        game.update_drops(&map, 0.0, &mut sounds);
        assert!(game.drops.is_empty());
        let before = game.fighters[0].inventory.ammo(Weapon::Enforcer);
        assert!(before > initial && game.fighters[0].dual_enforcers());

        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        let first_shot = game.time;
        game.time += 0.19;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert_eq!(game.fighters[0].ammo(), Some(before - 1));
        game.time += 0.02;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        let fighter = &game.fighters[0];
        assert_eq!(fighter.ammo(), Some(before - 2));
        assert_eq!(fighter.inventory.ammo(Weapon::Minigun), before - 2);
        assert_eq!(fighter.enforcer_hand_shot(0), (first_shot, false));
        assert_eq!(fighter.enforcer_hand_shot(1), (game.time, false));

        let alternate = Command {
            alternate: true,
            ..Command::default()
        };
        game.time = 4.0;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        let fighter = &game.fighters[0];
        assert!(fighter.enforcer_hand_shot(0).1 && fighter.enforcer_hand_shot(1).1);
        assert_eq!(fighter.ammo(), Some(before - 4));

        let art = &map.arsenal[&Weapon::Enforcer];
        let left = art.enforcer_offhand.as_deref().unwrap();
        let primary = Command {
            primary: true,
            ..Command::default()
        };
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, primary, &mut hits, &mut sounds);
        let recovery = game.time;
        let fighter = &game.fighters[0];
        assert!(
            fighter
                .enforcer_hand_animation(art, 0, recovery + 0.02)
                .1
                .is_some()
        );
        assert!(
            fighter
                .enforcer_hand_animation(left, 1, recovery + 0.02)
                .1
                .is_none()
        );
        assert!(
            fighter
                .enforcer_hand_animation(left, 1, recovery + ENFORCER_OFFHAND_DELAY + 0.02)
                .1
                .is_some()
        );
        game.time = fighter.ready_at;
        game.fire(&map, 0, primary, &mut hits, &mut sounds);
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, primary, &mut hits, &mut sounds);
        let fighter = &game.fighters[0];
        assert!(!fighter.enforcer_hand_shot(0).1 && !fighter.enforcer_hand_shot(1).1);
        assert_eq!(fighter.ammo(), Some(before - 6));
        game.time = fighter.ready_at;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        let windup = game.time;
        let fighter = &game.fighters[0];
        assert!(
            fighter
                .enforcer_hand_animation(art, 0, windup + 0.02)
                .1
                .is_some()
        );
        assert!(
            fighter
                .enforcer_hand_animation(left, 1, windup + 0.02)
                .1
                .is_none()
        );
        assert!(
            fighter
                .enforcer_hand_animation(left, 1, windup + ENFORCER_OFFHAND_DELAY + 0.02)
                .1
                .is_some()
        );

        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, primary, &mut hits, &mut sounds);
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        let left_pose = game.fighters[0]
            .enforcer_hand_animation(left, 1, game.time)
            .0;
        assert!(
            left.attack_end
                .frames
                .iter()
                .any(|frame| std::ptr::eq(frame.as_slice(), left_pose.current))
        );

        game.announce(&map, 5, "Head Shot!", &mut sounds);
        game.announce(&map, 1, "Double Kill!", &mut sounds);
        assert_eq!(game.combat_announcements().count(), 2);
        assert!(game.announcement().is_none());
        game.time += 2.1;
        assert_eq!(game.combat_announcements().count(), 0);
        game.announce(&map, 1, "Double Kill!", &mut sounds);
        game.reset_round(&mut map);
        assert_eq!(game.combat_announcements().count(), 0);
        assert!(!game.fighters[0].owns_dual_enforcers());
    }

    #[test]
    #[ignore = "requires the installed weapon and character packages"]
    fn armed_bots_draw_stock_weapon_models_and_choose_varied_rosters() {
        let (mut map, mut game) = flight_fixture();
        assert!(
            Weapon::ALL
                .into_iter()
                .all(|weapon| !map.arsenal[&weapon].held.is_empty()),
            "missing third-person weapon: {:?}",
            Weapon::ALL
                .into_iter()
                .find(|weapon| map.arsenal[weapon].held.is_empty())
        );
        let first = shuffle_characters(&map.characters, 1928);
        let second = shuffle_characters(&map.characters, 24227);
        assert_ne!(first, second);
        let models = first
            .iter()
            .take(map.characters.models.len())
            .map(|&id| map.characters.roster[id].model)
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(models.len(), map.characters.models.len());
        assert_eq!(
            first
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            map.characters.roster.len() - 1
        );
        for model in &map.characters.models {
            let pose = model.idle.sample(0.0).unwrap();
            assert!(
                pose.current.last().is_some_and(|face| face.flags & 1 != 0),
                "missing animation attachment"
            );
        }

        map.faces.clear();
        let bot = &mut game.fighters[1];
        bot.walker.position = Vec3(260.0, 0.0, 39.2);
        bot.yaw = std::f32::consts::PI;
        bot.body_yaw = bot.yaw;
        bot.snapshot_body();
        bot.weapon = Weapon::Enforcer;
        game.time = 3.0;
        game.fighters[0].weapon = Weapon::Shock;
        let camera = Camera {
            position: Vec3(120.0, -100.0, 58.0),
            yaw: 0.62,
            pitch: -0.1,
        };
        let mut armed = crate::render::Frame::new();
        armed.draw_deathmatch(&map, &camera, &game, 65.0, 1.0, false);
        assert!(!map.arsenal[&Weapon::Enforcer].held_two_handed);
        assert!(map.arsenal[&Weapon::Shock].held_two_handed);
        map.arsenal.get_mut(&Weapon::Enforcer).unwrap().held.clear();
        let mut unarmed = crate::render::Frame::new();
        unarmed.draw_deathmatch(&map, &camera, &game, 65.0, 1.0, false);
        assert!(
            armed
                .pixels
                .iter()
                .zip(&unarmed.pixels)
                .filter(|(a, b)| a != b)
                .count()
                > 45
        );
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn bio_alt_charge_and_release_emit_each_sound_once() {
        let (map, mut game) = flight_fixture();
        let bio = &map.arsenal[&Weapon::Bio];
        let charge = bio.load_sound.as_ref().unwrap();
        let release = bio.fire.as_ref().unwrap();
        let player = &mut game.fighters[0];
        player.inventory.grant_weapon(&map.arsenal, Weapon::Bio);
        player.weapon = Weapon::Bio;
        let ammo = player.inventory.ammo(Weapon::Bio);
        assert!(player.inventory.spend(Weapon::Bio, ammo - 2));
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        let held = Command {
            alternate: true,
            ..Command::default()
        };
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        for tick in 1..=5 {
            game.time = tick as f32 * 0.015;
            game.fire(&map, 0, held, &mut hits, &mut sounds);
        }
        assert!(game.bolts.is_empty());
        assert!(game.bio_charging(0));
        assert_eq!(
            sounds
                .waves()
                .filter(|wave| std::sync::Arc::ptr_eq(wave, charge))
                .count(),
            1
        );
        assert_eq!(
            sounds
                .waves()
                .filter(|wave| std::sync::Arc::ptr_eq(wave, release))
                .count(),
            0
        );
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert_eq!(game.bolts.len(), 1);
        assert!(!game.bio_charging(0));
        assert_eq!(
            sounds
                .waves()
                .filter(|wave| std::sync::Arc::ptr_eq(wave, release))
                .count(),
            1
        );
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn charged_bio_sticks_sprays_and_delays_its_explosion_in_a_match() {
        let (mut map, mut game) = flight_fixture();
        map.collision
            .add_box(Vec3(115.0, -100.0, 0.0), Vec3(135.0, 100.0, 180.0));
        game.time = 2.0;
        game.fighters[0]
            .inventory
            .grant_weapon(&map.arsenal, Weapon::Bio);
        game.fighters[0].weapon = Weapon::Bio;
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        game.fire(
            &map,
            0,
            Command {
                alternate: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        game.time += 1.2;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        let dt = 1.0 / 120.0;
        for _ in 0..60 {
            game.time += dt;
            game.move_bolts(&map, dt, &mut hits, &mut sounds);
            if game.bolts.first().is_some_and(|bolt| bolt.gel.is_some()) {
                break;
            }
        }
        let bolt = &game.bolts[0];
        let surface = bolt.gel.as_ref().unwrap();
        assert!(surface.normal.0 < -0.9 && surface.splashes >= 2);
        let art = &map.ordnance[ordnance::Kind::Glob as usize];
        assert!(
            art.bio_surface_visual(bolt.position, surface.normal, 0.05, bolt.payload.scale)
                .is_some()
        );
        assert!(
            sounds
                .waves()
                .any(|wave| std::sync::Arc::ptr_eq(wave, art.contact.as_ref().unwrap()))
        );
        assert!(game.traces.is_empty());

        game.time += 1.0 / 120.0;
        game.move_bolts(&map, 1.0 / 120.0, &mut hits, &mut sounds);
        assert_eq!(
            game.bolts
                .iter()
                .filter(|bolt| bolt.payload.kind == ordnance::Kind::Splash)
                .count(),
            2
        );
        game.intercept(&map, 0, 0, &mut hits, &mut sounds);
        let due = game.bolts[0].gel_trigger.unwrap();
        assert!(due > game.time && game.traces.is_empty());
        game.time = due + 0.001;
        game.move_bolts(&map, 1.0 / 120.0, &mut hits, &mut sounds);
        assert!(
            game.traces
                .iter()
                .any(|trace| trace.explosion == ordnance::Kind::Glob)
        );
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn bio_charge_grows_one_projectile_and_switching_or_bot_abort_cancels_it() {
        let map = arena();
        let mut game = Match::new(&map, 6, Rules::default());
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        let held = Command {
            alternate: true,
            ..Command::default()
        };
        for fighter in &mut game.fighters[..2] {
            fighter.inventory.grant_weapon(&map.arsenal, Weapon::Bio);
            fighter.weapon = Weapon::Bio;
        }
        let starting_ammo = game.fighters[0].ammo();
        game.fire(&map, 0, held, &mut hits, &mut sounds);
        game.time = 1.20;
        game.fire(
            &map,
            0,
            Command {
                slot: Some(2),
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert!(game.bolts.is_empty());
        assert_eq!(
            Some(game.fighters[0].inventory.ammo(Weapon::Bio)),
            starting_ammo
        );
        assert!(game.fighters[0].charge.is_none());

        let bot_ammo = game.fighters[1].ammo().unwrap();
        game.fire(&map, 1, held, &mut hits, &mut sounds);
        game.time = 1.8;
        game.fire(&map, 1, Command::default(), &mut hits, &mut sounds);
        assert_eq!(game.fighters[1].ammo(), Some(bot_ammo));
        assert!(game.bolts.is_empty());
        game.fire(&map, 1, held, &mut hits, &mut sounds);
        game.time = 2.91;
        game.fire(
            &map,
            1,
            Command {
                release_charge: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        let base = arsenal::shot(Weapon::Bio, true);
        assert_eq!(game.bolts.len(), 1);
        assert_eq!(game.bolts[0].owner, 1);
        assert!(game.bolts[0].payload.damage > base.damage);
        assert!(game.bolts[0].payload.scale > 1.0);
        assert_eq!(game.fighters[1].ammo(), Some(bot_ammo - 3));
    }

    #[test]
    #[ignore = "requires local GOTY assets"]
    fn bot_combat_holds_and_releases_its_own_rocket_charge() {
        let mut map = arena();
        map.collision = crate::collision::Collision::test_world();
        map.collision
            .add_box(Vec3(-900.0, -900.0, -96.0), Vec3(900.0, 900.0, 0.0));
        map.starts = vec![
            crate::map::Start {
                position: Vec3(440.0, 0.0, 39.2),
                yaw: std::f32::consts::PI,
                enabled: true,
            },
            crate::map::Start {
                position: Vec3(0.0, 0.0, 39.2),
                yaw: 0.0,
                enabled: true,
            },
        ];
        map.navigation_points.clear();
        map.movers.clear();
        map.lift_exits.clear();
        map.teleporters.clear();
        map.props.clear();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        game.fighters[0].protected_until = 0.0;
        let bot = &mut game.fighters[1];
        bot.inventory.grant_weapon(&map.arsenal, Weapon::Rocket);
        bot.weapon = Weapon::Rocket;
        let ammo_before = bot.ammo().unwrap();
        let mut charging = false;
        for _ in 0..150 {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
            charging |= game.fighters[1].charge.is_some();
            if !game.bolts.is_empty() {
                break;
            }
        }
        assert!(charging);
        assert_eq!(game.bolts.len(), 2);
        assert!(game.bolts.iter().all(|bolt| bolt.owner == 1));
        assert_eq!(game.fighters[1].ammo(), Some(ammo_before - 2));
    }

    #[test]
    #[ignore = "requires local GOTY map"]
    fn deck16_bot_executes_a_planned_jump() {
        let mut map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        let route = game
            .navigation
            .jumps()
            .filter(|jump| {
                jump.end.2 >= jump.start.2 - 12.0
                    && distance_squared(jump.start, game.fighters[0].walker.position)
                        > 220.0_f32.powi(2)
            })
            .find_map(|jump| {
                match game
                    .navigation
                    .next_step(&map.collision, jump.start, jump.end)
                {
                    Some(Step::Jump(first)) if distance_squared(first.end, jump.end) < 1.0 => {
                        Some(first)
                    }
                    _ => None,
                }
            })
            .expect("the stock map has a usable directed jump");
        game.fighters[0].protected_until = f32::INFINITY;
        let bot = &mut game.fighters[1];
        bot.walker = Walker::spawn(&map.collision, route.start);
        bot.bot.goal = Some(Step::Jump(route));
        let mut airborne = false;
        for _ in 0..360 {
            game.step(&mut map, Command::default(), 1.0 / 144.0);
            airborne |= !game.fighters[1].walker.grounded;
            if game.fighters[1].bot.goal.is_none() {
                break;
            }
        }
        let bot = &game.fighters[1];
        assert!(airborne && bot.walker.grounded);
        assert!(
            bot.bot.goal.is_none()
                && distance_squared(bot.walker.position, route.end) < 56.0_f32.powi(2),
            "bot stopped at {:?}, expected {:?}",
            bot.walker.position,
            route.end
        );
    }

    #[test]
    #[ignore = "requires local GOTY asset fixtures"]
    fn bot_runs_up_jumps_and_lands_across_a_gap_without_spending_boots() {
        let mut map = arena();
        map.collision = crate::collision::Collision::test_world();
        map.movers.clear();
        map.teleporters.clear();
        map.lift_exits.clear();
        map.props.clear();
        let entry = Vec3(0.0, 0.0, 39.2);
        let exit = Vec3(231.0, 0.0, 39.2);
        map.starts = vec![crate::map::Start {
            position: Vec3(-175.0, 0.0, 39.2),
            yaw: 0.0,
            enabled: true,
        }];
        map.navigation_points = vec![entry, exit];
        map.collision
            .add_box(Vec3(-270.0, -105.0, -95.0), Vec3(73.0, 105.0, 0.0));
        map.collision
            .add_box(Vec3(160.0, -105.0, -95.0), Vec3(400.0, 105.0, 0.0));
        for dt in [1.0 / 60.0, 1.0 / 240.0] {
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    bots: 1,
                    ..Rules::default()
                },
            );
            game.fighters[0].protected_until = f32::INFINITY;
            let bot = &mut game.fighters[1];
            bot.walker = Walker::spawn(&map.collision, entry);
            bot.yaw = 1.0;
            bot.power.boot_charges = 3;
            let from = bot.walker.position;
            let route = game.navigation.next_step(&map.collision, from, exit);
            assert!(matches!(route, Some(Step::Jump(_))), "{route:?}");
            bot.bot.goal = route;
            let mut rose = false;
            for _ in 0..(2.7 / dt) as usize {
                game.step(&mut map, Command::default(), dt);
                let bot = &game.fighters[1];
                rose |= bot.walker.position.2 > from.2 + 28.0;
                if bot.bot.goal.is_none() {
                    break;
                }
            }
            let bot = &game.fighters[1];
            assert!(rose, "crossing must leave the platform with an upward jump");
            assert!(
                bot.walker.grounded && bot.walker.position.0 > 178.0,
                "failed to land at {dt}s: {:?}",
                bot.walker.position
            );
            assert_eq!(bot.boot_charges(), 3);
        }
        map.collision
            .add_box(Vec3(117.0, -115.0, -100.0), Vec3(128.0, 115.0, 180.0));
        let navigation = Navigation::new(&map);
        assert!(
            navigation.next_step(&map.collision, entry, exit).is_none(),
            "a solid wall must invalidate the edge"
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn an_intercepted_projectile_credits_its_attacker_and_respects_cover() {
        let mut map = arena();
        let mut orientation = None;
        for start in 0..map.starts.len() {
            let pawn = Fighter::spawn(&map, start, 0.0);
            for index in 0..4 {
                let yaw = (index as f32) * std::f32::consts::FRAC_PI_2;
                let direction = Vec3(yaw.cos(), yaw.sin(), 0.0);
                let camera = Camera {
                    yaw,
                    ..pawn.camera(&map)
                };
                let origin = shock::assets(&map).unwrap().beam_origin(&camera);
                if pawn.walker.grounded && map.collision.ray(origin, direction * 435.0).is_none() {
                    orientation = Some((start, origin, yaw, direction));
                    break;
                }
            }
            if orientation.is_some() {
                break;
            }
        }
        let (start, eye, yaw, direction) = orientation.expect("clear lane for the interception");
        for cover in [false, true] {
            let mut game = Match::new(
                &map,
                start,
                Rules {
                    bots: 1,
                    ..Rules::default()
                },
            );
            game.time = 2.0;
            game.fighters[0].yaw = yaw;
            game.fighters[0]
                .inventory
                .pickup(&map.arsenal, Weapon::Shock);
            game.fighters[0].weapon = Weapon::Shock;
            game.fighters[1].walker.position = eye + direction * 375.0;
            game.fighters[1].health = 15;
            let payload = ProjectilePayload {
                kind: super::super::ordnance::Kind::Rocket,
                damage: 85,
                blast: 144.0,
                gravity: 0.0,
                rebounds: 0,
                scale: 1.0,
            };
            for offset in [154.0, 268.0] {
                game.bolts.push(Bolt {
                    owner: 1,
                    position: eye + direction * offset,
                    velocity: Vec3::default(),
                    born: 0.0,
                    expires: 9.0,
                    payload,
                    pilot: None,
                    next_trail: 0.0,
                    gel: None,
                    gel_trigger: None,
                    flight_audio: None,
                    seeking: None,
                });
            }
            if cover {
                let center = eye + direction * 205.0;
                let side = Vec3(-direction.1, direction.0, 0.0);
                let bounds = Vec3(direction.0.abs(), direction.1.abs(), 0.0) * 4.0
                    + Vec3(side.0.abs(), side.1.abs(), 0.0) * 65.0
                    + Vec3(0.0, 0.0, 72.0);
                map.collision.add_box(center - bounds, center + bounds);
            }
            let mut hits = Vec::new();
            let mut sounds = SoundEvents::default();
            game.fire(
                &map,
                0,
                Command {
                    primary: true,
                    ..Command::default()
                },
                &mut hits,
                &mut sounds,
            );
            assert_eq!(game.bolts.len(), usize::from(cover));
            assert_eq!(game.traces.len(), if cover { 1 } else { 2 });
            for hit in hits {
                game.apply_hit(&map, hit, &mut sounds);
            }
            assert_eq!(game.fighters[0].score, i16::from(!cover));
            assert_eq!(game.fighters[1].score, 0);
        }
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn match_powerups_are_personal_and_compose_with_armor_and_shots() {
        let mut map = arena();
        let start = (0..map.starts.len())
            .find(|&id| {
                let pawn = Fighter::spawn(&map, id, 0.0);
                pawn.walker.grounded && !map.collision.regions.at(pawn.walker.position).water
            })
            .unwrap();
        let mut game = Match::new(
            &map,
            start,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        game.time = 2.0;
        let pawn = &mut game.fighters[0];
        for item in [
            Item::Armor(super::super::ArmorKind::Belt),
            Item::Power(Powerup::Boots, 3),
            Item::Power(Powerup::Damage, 300),
            Item::Power(Powerup::Invisibility, 59),
            Item::Gun(Weapon::Rocket),
        ] {
            assert!(take_item(&map.arsenal, pawn, item, game.time));
        }
        assert_eq!(game.fighters[1].boot_charges(), 0);
        assert_eq!(game.fighters[1].amp_left(game.time), 0.0);
        assert_eq!(game.fighters[0].invis_left(game.time), 30.0);
        let mut sounds = SoundEvents::default();
        game.apply_hit(
            &map,
            Hit {
                point: None,
                kind: HitKind::Impact,
                bypass_armor: false,
                victim: 0,
                owner: Some(1),
                damage: 45,
                impulse: Vec3::default(),
            },
            &mut sounds,
        );
        assert_eq!(game.fighters[0].health, 100);
        assert_eq!(game.fighters[0].armor(), 105);
        game.fighters[0].weapon = Weapon::Rocket;
        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut Vec::new(),
            &mut sounds,
        );
        game.fire(&map, 0, Command::default(), &mut Vec::new(), &mut sounds);
        assert_eq!(
            game.bolts[0].payload.damage,
            arsenal::shot(Weapon::Rocket, false).damage * 3
        );
        game.step(
            &mut map,
            Command {
                jump: true,
                ..Command::default()
            },
            1.0 / 60.0,
        );
        assert_eq!(game.fighters[0].boot_charges(), 2);
        assert!(game.fighters[0].walker.velocity().2 > map.collision.profile.jump_speed);
        game.step(
            &mut map,
            Command {
                jump: true,
                ..Command::default()
            },
            1.0 / 60.0,
        );
        assert_eq!(
            game.fighters[0].boot_charges(),
            2,
            "holding jump in the air must not spend boots"
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn recent_knockback_earns_credit_for_a_fall() {
        let map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 2,
                ..Rules::default()
            },
        );
        game.time = 2.0;
        let mut sounds = SoundEvents::default();
        for victim in [1, 2] {
            game.apply_hit(
                &map,
                Hit {
                    point: None,
                    kind: HitKind::Impact,
                    bypass_armor: false,
                    victim,
                    owner: Some(0),
                    damage: 20,
                    impulse: Vec3(200.0, 0.0, 0.0),
                },
                &mut sounds,
            );
        }
        for (victim, elapsed) in [(1, 0.5), (2, 5.0)] {
            game.time = 2.0 + elapsed;
            game.apply_hit(
                &map,
                Hit {
                    point: None,
                    kind: HitKind::Impact,
                    bypass_armor: false,
                    victim,
                    owner: None,
                    damage: u16::MAX,
                    impulse: Vec3::default(),
                },
                &mut sounds,
            );
        }
        assert_eq!(game.fighters[0].score, 1);
        assert_eq!(game.fighters[1].score, 0);
        assert_eq!(game.fighters[2].score, -1);
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn a_weapon_pickup_goes_to_one_fighter_and_controls_their_next_shot() {
        let mut map = arena();
        let mut match_ = Match::new(
            &map,
            6,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        let pickup = map
            .props
            .iter()
            .position(|prop| prop.visible && matches!(prop.item, Some(Item::Gun(Weapon::Rocket))))
            .expect("Deck16 rocket launcher pickup");
        let point = map.props[pickup].position;
        for fighter in &mut match_.fighters {
            fighter.walker = Walker::spawn(&map.collision, point);
        }
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        match_.collect(&mut map, &mut sounds);
        assert!(!map.props[pickup].visible);
        assert_eq!(match_.fighters[0].weapon, Weapon::Rocket);
        assert!(!match_.fighters[1].inventory.owns(Weapon::Rocket));
        let ammo = match_.fighters[0].ammo().unwrap();
        match_.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert!(match_.bolts.is_empty(), "equipping delays firing");
        match_.time = 1.0;
        match_.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        match_.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert_eq!(match_.fighters[0].ammo(), Some(ammo - 1));
        assert!(match_.bolts[0].payload.kind == super::super::ordnance::Kind::Rocket);
        assert_eq!(match_.bolts[0].owner, 0);
        match_.fire(
            &map,
            0,
            Command {
                slot: Some(2),
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert_eq!(match_.fighters[0].weapon, Weapon::Enforcer);
        match_.fire(
            &map,
            0,
            Command {
                slot: Some(9),
                ..Command::default()
            },
            &mut hits,
            &mut sounds,
        );
        assert_eq!(match_.fighters[0].ammo(), Some(ammo - 1));
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn every_weapon_feeds_the_shared_match_simulation() {
        let map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        for weapon in Weapon::ALL
            .into_iter()
            .filter(|&weapon| weapon != Weapon::Translocator)
        {
            for alternate in [false, true] {
                game.time += 10.0;
                let fighter = &mut game.fighters[1];
                fighter.inventory.grant_weapon(&map.arsenal, weapon);
                fighter.inventory.grant_ammo(&map.arsenal, weapon, u16::MAX);
                fighter.equip(&map.arsenal, weapon, game.time, &mut sounds, false);
                game.time = game.time.max(fighter.ready_at);
                let ammo_before = fighter.inventory.ammo(weapon);
                let bolts_before = game.bolts.len();
                let shot = arsenal::shot(weapon, alternate);
                game.fire(
                    &map,
                    1,
                    Command {
                        primary: !alternate,
                        alternate,
                        ..Command::default()
                    },
                    &mut hits,
                    &mut sounds,
                );
                if weapon == Weapon::Hammer && !alternate {
                    game.time += 1.4;
                    game.fire(&map, 1, Command::default(), &mut hits, &mut sounds);
                }
                if weapon == Weapon::Enforcer && alternate {
                    game.time = game.fighters[1].ready_at;
                    game.fire(
                        &map,
                        1,
                        Command {
                            alternate: true,
                            ..Command::default()
                        },
                        &mut hits,
                        &mut sounds,
                    );
                }
                if arsenal::charge_profile(weapon, alternate).is_some() {
                    assert_eq!(game.bolts.len(), bolts_before);
                    game.fire(
                        &map,
                        1,
                        Command {
                            release_charge: true,
                            ..Command::default()
                        },
                        &mut hits,
                        &mut sounds,
                    );
                }
                assert_eq!(
                    game.fighters[1].inventory.ammo(weapon),
                    ammo_before - shot.ammo,
                    "{weapon:?}"
                );
                match shot.path {
                    Path::Missile { kind, .. } => {
                        let count = if kind == ordnance::Kind::Chunk { 8 } else { 1 };
                        assert_eq!(game.bolts.len(), bolts_before + count, "{weapon:?}");
                        let bolt = game.bolts.last().unwrap();
                        assert_eq!(bolt.owner, 1);
                        assert!(bolt.payload.kind == kind);
                    }
                    Path::Trace { .. } | Path::Shock => {
                        assert_eq!(game.fighters[1].fired_at, game.time)
                    }
                    Path::Zoom => assert!(game.fighters[1].zoomed()),
                }
            }
        }
        assert!(game.fighters[1].inventory.ammo(Weapon::Enforcer) > 0);
        assert_eq!(
            game.fighters[1].inventory.ammo(Weapon::Minigun),
            game.fighters[1].inventory.ammo(Weapon::Enforcer)
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn special_weapons_keep_match_charge_zoom_and_lock_state() {
        let (map, mut game) = flight_fixture();
        let mut sounds = SoundEvents::default();
        let mut hits = Vec::new();
        let primary = Command {
            primary: true,
            ..Command::default()
        };
        let alternate = Command {
            alternate: true,
            ..Command::default()
        };
        let shooter = &mut game.fighters[0];
        shooter.inventory.grant_weapon(&map.arsenal, Weapon::Rocket);
        shooter.weapon = Weapon::Rocket;
        game.fighters[1].walker.position = Vec3(520.0, 0.0, 39.2);
        game.time = 2.0;
        game.update_rocket_locks(&map, &mut sounds);
        assert!(!game.fighters[0].rocket_locked);
        game.time += super::super::ROCKET_LOCK_TIME + 0.01;
        game.update_rocket_locks(&map, &mut sounds);
        assert!(game.hud_state(&map, 1.0).rocket_locked);
        game.fire(&map, 0, primary, &mut hits, &mut sounds);
        game.time += 0.01;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert!(game.bolts[0].seeking.is_some());
        game.fighters[1].walker.position.1 = 135.0;
        game.time += 0.11;
        game.move_bolts(&map, 1.0 / 120.0, &mut hits, &mut sounds);
        assert!(game.bolts[0].velocity.1 > 20.0);

        game.time += 3.0;
        game.fighters[0].weapon = Weapon::Enforcer;
        let before = game.fighters[0].ammo();
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        assert_eq!(game.fighters[0].ammo(), before);
        assert!(game.fighters[0].enforcer_windup.is_some());
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        assert_eq!(game.fighters[0].ammo(), before.map(|ammo| ammo - 1));
        game.time = game.fighters[0].ready_at;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert!(game.fighters[0].enforcer_recover.is_some());

        let player = &mut game.fighters[0];
        player.inventory.grant_weapon(&map.arsenal, Weapon::Sniper);
        player.weapon = Weapon::Sniper;
        game.fire_step(&map, 0, alternate, 0.1, &mut hits, &mut sounds);
        let first = game.fighters[0].field_of_view(90.0);
        game.fire_step(&map, 0, alternate, 0.2, &mut hits, &mut sounds);
        let held = game.fighters[0].field_of_view(90.0);
        assert!(first < 90.0 && held < first);
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert_eq!(game.fighters[0].field_of_view(90.0), held);
        game.fire(&map, 0, alternate, &mut hits, &mut sounds);
        assert_eq!(game.fighters[0].field_of_view(90.0), 90.0);

        game.time += 3.0;
        game.fighters[0].weapon = Weapon::Hammer;
        game.fighters[0].pitch = -1.3;
        game.fire(&map, 0, primary, &mut hits, &mut sounds);
        assert!(game.fighters[0].hammer_charge.is_some());
        game.time += 1.5;
        game.fire(&map, 0, Command::default(), &mut hits, &mut sounds);
        assert!(game.fighters[0].hammer_charge.is_none());
        assert!(game.fighters[0].walker.velocity().2 > 100.0);
        assert!(!game.hammer_effects.is_empty());
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn deck16_team_bots_leave_spawn_and_collect_supplies() {
        let mut map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                mode: Mode::TeamDeathmatch,
                bots: 5,
                frag_limit: 0,
                seconds: 0,
                ..Rules::default()
            },
        );
        let starts: Vec<_> = game
            .fighters
            .iter()
            .map(|bot| bot.walker.position)
            .collect();
        let mut moved = [false; 6];
        let mut armed = [false; 6];
        let mut equipped_team = [false; 2];
        let mut team_armor = [false; 2];
        for _ in 0..(60 * 60) {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
            for (id, bot) in game.fighters.iter().enumerate().skip(1) {
                moved[id] |= distance_squared(starts[id], bot.walker.position) > 100.0_f32.powi(2);
                armed[id] |= Weapon::ALL.into_iter().any(|weapon| {
                    weapon.switch_priority() > Weapon::Enforcer.switch_priority()
                        && bot.inventory.owns(weapon)
                });
                let team = bot.team.unwrap();
                equipped_team[team] |= armed[id];
                team_armor[team] |= bot.armor.iter().any(|&amount| amount > 0);
            }
        }
        assert!(
            moved[1..].iter().all(|&value| value),
            "bots leaving spawn: {moved:?}"
        );
        assert!(
            equipped_team.into_iter().all(|value| value),
            "bots arming: {armed:?}"
        );
        assert!(
            team_armor.into_iter().any(|value| value),
            "no bot picked up armor"
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn deck16_and_liandri_complete_matches_across_difficulties() {
        for name in ["DM-Deck16][", "DM-Liandri"] {
            let path = std::path::PathBuf::from(format!("local/goty/Maps/{name}.unr"));
            let bytes = std::fs::read(&path).unwrap();
            let mut map = Map::load(&Package::read(&bytes).unwrap(), Some(&path)).unwrap();
            if path.with_file_name("../Sounds/Announcer.uax").is_file() {
                assert!(map.match_announcer.iter().all(Option::is_some));
            }
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    bots: 3,
                    seconds: 45,
                    frag_limit: 2,
                    ..Rules::default()
                },
            );
            for difficulty in [Difficulty::Easy, Difficulty::Standard, Difficulty::Hard] {
                game.rules.difficulty = difficulty;
                game.restart(&mut map);
                let starts = game
                    .fighters
                    .iter()
                    .map(|fighter| fighter.walker.position)
                    .collect::<Vec<_>>();
                let mut left_spawn = vec![false; starts.len()];
                for _ in 0..(120 * 60 + 4) {
                    game.step(&mut map, Command::default(), 1.0 / 60.0);
                    for ((left_spawn, fighter), &start) in
                        left_spawn.iter_mut().zip(&game.fighters).zip(&starts)
                    {
                        *left_spawn |=
                            distance_squared(start, fighter.walker.position) > 45.0_f32.powi(2);
                    }
                    if game.finished {
                        break;
                    }
                }
                assert!(game.finished, "{name} {difficulty:?} did not finish");
                assert!(
                    left_spawn.iter().skip(1).all(|&moved| moved),
                    "{name} {difficulty:?} had a bot stall at spawn"
                );
                assert!(
                    game.fighters
                        .iter()
                        .skip(1)
                        .any(|bot| bot.fired_count > 0 || bot.score > 0),
                    "{name} {difficulty:?} had no bot combat"
                );
                game.step(
                    &mut map,
                    Command {
                        restart: true,
                        ..Command::default()
                    },
                    1.0 / 60.0,
                );
                assert!(
                    !game.finished
                        && game.time == 0.0
                        && game.fighters.iter().all(|fighter| fighter.score == 0)
                );
            }
        }
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn hard_bot_returns_fire_before_easy_bot() {
        let map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        let bot = &game.fighters[1];
        let eye = bot.camera(&map).position;
        let (delta, opponent) = [
            Vec3(135.0, 0.0, 0.0),
            Vec3(0.0, 135.0, 0.0),
            Vec3(-135.0, 0.0, 0.0),
            Vec3(0.0, -135.0, 0.0),
        ]
        .into_iter()
        .find_map(|offset| {
            let walker = Walker::spawn(&map.collision, bot.walker.position + offset);
            let delta = walker.position + Vec3(0.0, 0.0, 12.0) - eye;
            map.collision
                .ray(eye, delta)
                .is_none()
                .then_some((delta, walker))
        })
        .expect("a clear firing lane");
        game.fighters[0].walker = opponent;
        game.fighters[0].protected_until = 0.0;
        let (yaw, pitch) = aim_error(delta, 0.0, 0.0);
        game.fighters[1].yaw = yaw;
        game.fighters[1].pitch = pitch;
        for (difficulty, fires) in [(Difficulty::Easy, false), (Difficulty::Hard, true)] {
            game.rules.difficulty = difficulty;
            game.fighters[1].bot = Bot::default();
            game.time = 0.0;
            let opening = game.bot_command(&map, 1, 1.0 / 60.0);
            assert!(!opening.primary && !opening.alternate);
            game.time = 0.32;
            assert_eq!(game.bot_command(&map, 1, 1.0 / 60.0).primary, fires);
        }
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn standard_bot_has_an_opening_and_misses_in_a_close_duel() {
        let (mut map, _) = flight_fixture();
        map.starts[1].position = Vec3(260.0, 0.0, 39.2);
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                difficulty: Difficulty::Standard,
                ..Rules::default()
            },
        );
        let mut shots = Vec::new();
        let mut hits = 0;
        for _ in 0..(60 * 8) {
            let before = game.fighters[0].health;
            game.step(&mut map, Command::default(), 1.0 / 60.0);
            let bot = &game.fighters[1];
            if bot.fired_count as usize > shots.len() {
                shots.push(bot.fired_at);
                hits += usize::from(game.fighters[0].health < before);
                game.fighters[0].health = 100;
            }
        }
        assert!(shots.len() >= 6, "shots: {shots:?}");
        assert!(shots[0] >= 0.4, "first shot: {}", shots[0]);
        assert!(
            shots.windows(2).all(|s| s[1] - s[0] >= 0.38),
            "shots: {shots:?}"
        );
        assert!(
            hits > 0 && hits < shots.len(),
            "{hits}/{} hits",
            shots.len()
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn bot_keeps_its_target_through_a_brief_occlusion() {
        let (mut map, _) = flight_fixture();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 2,
                ..Rules::default()
            },
        );
        for (id, x, y) in [(0, 400.0, 0.0), (1, 0.0, 0.0), (2, 365.0, 220.0)] {
            let fighter = &mut game.fighters[id];
            fighter.walker = Walker::spawn(&map.collision, Vec3(x, y, 39.2));
            fighter.yaw = 0.0;
            fighter.protected_until = 0.0;
        }
        game.time = 2.0;
        game.bot_command(&map, 1, 1.0 / 120.0);
        let reaction = game.fighters[1].bot.react_at;
        assert_eq!(game.fighters[1].bot.target, Some(0));
        game.fighters[2].walker.position = Vec3(320.0, 120.0, 39.2);
        game.time = 3.0;
        game.bot_command(&map, 1, 1.0 / 120.0);
        assert_eq!(game.fighters[1].bot.target, Some(0));
        map.collision
            .add_box(Vec3(180.0, -42.0, 0.0), Vec3(220.0, 42.0, 100.0));
        game.time = 3.1;
        let behind_cover = game.bot_command(&map, 1, 1.0 / 120.0);
        assert_eq!(game.fighters[1].bot.target, Some(0));
        assert!(!behind_cover.primary && !behind_cover.alternate);
        game.fighters[0].walker.position = Vec3(400.0, -120.0, 39.2);
        game.time = 3.2;
        game.bot_command(&map, 1, 1.0 / 120.0);
        assert_eq!(game.fighters[1].bot.target, Some(0));
        assert_eq!(game.fighters[1].bot.react_at, reaction);

        game.fighters[0].walker.position = Vec3(400.0, 0.0, 39.2);
        game.time = 3.24;
        game.bot_command(&map, 1, 1.0 / 120.0);
        game.fighters[0].walker.position = Vec3(400.0, -120.0, 39.2);
        game.time = 3.39;
        let reacquired = game.bot_command(&map, 1, 1.0 / 120.0);
        assert_eq!(game.fighters[1].bot.target, Some(0));
        assert!(game.fighters[1].bot.react_at > game.time + 0.35);
        assert!(!reacquired.primary && !reacquired.alternate);
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn bot_respawns_on_a_fresh_safe_start_and_keeps_its_score() {
        let (mut map, _) = flight_fixture();
        map.collision
            .add_box(Vec3(-120.0, 200.0, 0.0), Vec3(120.0, 215.0, 160.0));
        map.starts = [
            Vec3(0.0, 0.0, 39.2),
            Vec3(520.0, 0.0, 39.2),
            Vec3(0.0, 535.0, 39.2),
            Vec3(830.0, 0.0, 39.2),
            Vec3(0.0, -650.0, 500.0),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, position)| crate::map::Start {
            position,
            yaw: 0.0,
            enabled: index != 3,
        })
        .collect();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        assert!(!map.objective_art.teleport_burst.frames.is_empty());
        assert!(map.objective_art.teleport_sound.is_some());
        assert_eq!(game.spawn_effects.visible(0.0).count(), 2);
        assert_eq!(game.fighters[1].spawn, 2);
        let bot = &mut game.fighters[1];
        bot.health = 0;
        bot.score = 3;
        bot.deaths = 1;
        bot.stats.kills = 4;
        bot.fell_at = Some(0.0);
        game.time = 1.0;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        assert_eq!(game.fighters[1].health, 0);
        game.time = 2.0;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        let bot = &game.fighters[1];
        let (effect, yaw, age) = game.spawn_effects.visible(game.time).next().unwrap();
        assert!(distance_squared(effect, bot.walker.position) < 0.01);
        assert_eq!((yaw, age), (bot.yaw, 0.0));
        assert_eq!(
            game.spawn_effects
                .visible(game.time + crate::teleport::BURST_TIME)
                .count(),
            0
        );
        assert_eq!(bot.spawn, 1);
        assert_eq!((bot.score, bot.deaths, bot.health), (3, 1, 100));
        assert_eq!(bot.stats.kills, 4);
        assert!(bot.walker.grounded && bot.protected_until > game.time);
        let (before, yaw_before) = bot.body_transform(0.0);
        let (after, yaw_after) = bot.body_transform(1.0);
        assert!(
            distance_squared(before, after) < 0.001
                && angle_delta(yaw_after, yaw_before).abs() < 0.001
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn match_renders_shared_hud_and_reuploads_deck16_after_logo() {
        use crate::render::{Frame, commands::LIGHTMAPS};

        let logo_path = std::path::Path::new("local/goty/Maps/UT-Logo-Map.unr");
        let logo_bytes = std::fs::read(logo_path).unwrap();
        let logo = Map::load(&Package::read(&logo_bytes).unwrap(), Some(logo_path)).unwrap();
        let map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 0,
                ..Rules::default()
            },
        );
        game.time = 1.0;
        let mut sounds = SoundEvents::default();
        game.fire(
            &map,
            0,
            Command {
                primary: true,
                ..Command::default()
            },
            &mut Vec::new(),
            &mut sounds,
        );
        assert_eq!(game.fighters[0].ammo(), Some(29));
        assert_eq!(game.fighters[0].ready_at, game.time + 0.32);
        assert_eq!(game.ballistics.cases.len(), 1);
        assert!(game.traces.is_empty());
        let camera = game.fighters[0].camera(&map);
        let mut frame = Frame::hardware(&map);
        frame.draw_deathmatch(&map, &camera, &game, 90.0, 1.0, false);
        let first = frame.commands.take().unwrap();
        let menu = Frame::hardware(&logo).commands.unwrap();
        let mut frame = Frame::hardware(&map);
        frame.draw_deathmatch(&map, &camera, &game, 90.0, 1.0, false);
        let resumed = frame.commands.unwrap();
        assert_ne!(first.scene_id, menu.scene_id);
        assert_ne!(menu.scene_id, resumed.scene_id);
        assert_ne!(first.scene_id, resumed.scene_id);
        let atlas = |commands: &crate::render::commands::DrawList| {
            let (_, image, _) = commands
                .uploads
                .iter()
                .find(|(key, _, _)| *key == LIGHTMAPS)
                .unwrap();
            (image.width, image.height, image.pixels.len())
        };
        assert_eq!(atlas(&first), atlas(&resumed));
        assert!(resumed.passes[1].batches().next().is_some());
        assert!(resumed.passes[3].batches().next().is_some());
        for texture in [&map.hud.elements, &map.hud.weapons] {
            let key = std::ptr::from_ref(texture.as_ref().unwrap().image(0.0)) as usize;
            assert!(
                resumed.passes[4]
                    .batches()
                    .any(|(material, _)| material.texture == key)
            );
        }
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    #[cfg(windows)]
    fn scoreboard_draws_all_modes_during_play_and_after_the_match() {
        use crate::{hud::Hud, render::Frame};

        let hud = Hud::new();
        for (mode, name) in [
            (Mode::Deathmatch, "DM-Deck16][.unr"),
            (Mode::TeamDeathmatch, "DM-Deck16][.unr"),
            (Mode::LastManStanding, "DM-Deck16][.unr"),
            (Mode::CaptureTheFlag, "CTF-Niven.unr"),
            (Mode::Domination, "DOM-Sesmar.unr"),
            (Mode::Assault, "AS-Frigate.unr"),
        ] {
            let path = std::path::Path::new("local/reference-client/Maps").join(name);
            let bytes = std::fs::read(&path).unwrap();
            let map = Map::load(&Package::read(&bytes).unwrap(), Some(&path)).unwrap();
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    mode,
                    bots: 5,
                    seconds: 300,
                    ..Rules::default()
                },
            );
            game.time = 62.0;
            game.fighters[0].score = 9;
            game.fighters[0].deaths = 2;
            if mode == Mode::CaptureTheFlag {
                let enemy = map.flag_bases[1 - game.fighters[0].team.unwrap()].unwrap();
                game.fighters[0].walker.position = enemy;
                game.objectives.tick(&map, &mut game.fighters, game.time);
                assert!(game.fighter_carries_flag(0));
            }
            if mode.team_based() {
                game.objectives.scores = [2, 1];
            }

            let draw = |game: &Match, show, [width, height]: [usize; 2]| {
                let mut frame = Frame::new();
                frame.width = width;
                frame.height = height;
                frame.pixels.resize(width * height, 0);
                hud.draw_deathmatch(
                    &mut frame,
                    game,
                    &map,
                    show,
                    true,
                    "Enter for rematch    Esc for menu",
                );
                frame
            };
            let size = [1280, 720];
            let live = draw(&game, true, size);
            assert_ne!(draw(&game, false, size).pixels, live.pixels, "{mode:?}");
            for size in [size, [640, 480], [540, 800]] {
                let frame = draw(&game, true, size);
                let rows = frame.pixels.chunks_exact(size[0]);
                assert!(rows.clone().all(|row| row[0] == 0 && row[size[0] - 1] == 0));
                assert!(rows.take(6).flatten().all(|&p| p == 0));
                assert!(frame.pixels.iter().any(|&p| p != 0));
            }
            let mut hardware = Frame::hardware(&map);
            (hardware.width, hardware.height) = (size[0], size[1]);
            hud.draw_deathmatch(&mut hardware, &game, &map, true, true, "");
            let hud_pass = &hardware.commands.as_ref().unwrap().passes[4];
            use crate::render::commands::Mode as DrawMode;
            assert!(
                hud_pass
                    .batches()
                    .any(|(material, _)| material.mode == DrawMode::Flash)
            );
            assert!(
                hud_pass
                    .batches()
                    .any(|(material, _)| material.mode == DrawMode::Screen)
            );
            game.fighters[0].health = 0;
            game.fighters[0].deaths += 1;
            let dead = draw(&game, true, size);
            assert_ne!(dead.pixels, live.pixels, "{mode:?}");
            game.finished = true;
            let result = draw(&game, false, size);
            assert_ne!(result.pixels, dead.pixels, "{mode:?}");
            assert_eq!(result.pixels, draw(&game, true, size).pixels, "{mode:?}");
        }
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn wounded_bot_leaves_combat_to_collect_health() {
        let mut map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        game.fighters[0].protected_until = f32::INFINITY;
        let (pickup, walker) = map
            .props
            .iter()
            .enumerate()
            .filter(|(_, prop)| prop.visible && matches!(prop.item, Some(Item::Health(..))))
            .find_map(|(index, prop)| {
                (0..8).find_map(|step| {
                    let yaw = step as f32 * std::f32::consts::TAU / 8.0;
                    let offset = Vec3(yaw.cos() * 140.0, yaw.sin() * 140.0, 8.0);
                    let walker = Walker::spawn(&map.collision, prop.position + offset);
                    (walker.grounded && matches!(
                        game.navigation.next_step(&map.collision, walker.position, prop.position),
                        Some(Step::Walk(point)) if near_waypoint(point, prop.position)
                    )).then_some((index, walker))
                })
            })
            .expect("a reachable health pickup on Deck16");
        for (id, prop) in map.props.iter_mut().enumerate() {
            if matches!(prop.item, Some(Item::Health(..))) && id != pickup {
                prop.visible = false;
            }
        }
        game.fighters[1].walker = walker;
        game.fighters[1].health = 20;
        let retreat = try_retreat(
            &game.navigation,
            &map,
            &mut game.fighters[1],
            &Difficulty::Standard.combat(),
            true,
            false,
            game.time,
            1.0 / 60.0,
        )
        .unwrap();
        assert!(!retreat.primary && !retreat.alternate);
        assert_eq!(
            game.fighters[1].bot.retreat.as_ref().unwrap().pickup,
            pickup
        );
        for _ in 0..120 {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
            if !map.props[pickup].visible {
                break;
            }
        }
        assert!(!map.props[pickup].visible);
        assert!(game.fighters[1].health > 20);
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn bot_pose_uses_locomotion_fire_and_damage_clips() {
        let map = arena();
        let start = (0..map.starts.len())
            .find(|&id| {
                let pawn = Fighter::spawn(&map, id, 0.0);
                pawn.walker.grounded && !map.collision.regions.at(pawn.walker.position).water
            })
            .unwrap();
        let mut pawn = Fighter::spawn(&map, start, 0.0);
        pawn.yaw = 0.0;
        pawn.capture_body();
        let pose = |pawn: &Fighter, clip: &super::super::Motion, time| {
            assert!(std::ptr::eq(
                pawn.pose(&map, 1, time).unwrap().current,
                clip.frames[0].as_slice()
            ));
        };
        pose(&pawn, &map.player_idle, 0.0);
        pawn.fired_at = 0.0;
        pose(&pawn, &map.player_clips.fire, 0.0);
        pawn.walker.add_velocity(Vec3(250.0, 0.0, 0.0));
        pose(&pawn, &map.player_clips.air, 0.0);
        pawn.walker.grounded = true;
        pawn.update_gait(0.0);
        pose(&pawn, &map.player_clips.fire_run, 0.0);
        pawn.update_gait(0.05);
        let previous = pawn.body_frame(&map, 1, 0.0);
        pawn.update_animation(&map, 1, previous, 1.0);
        let (current, transition) = pawn.rendered_pose(&map, 1, 1.06, 0.0).unwrap();
        let (previous, weight) = transition.unwrap();
        assert!((weight - 0.5).abs() < 0.001);
        assert!(!std::ptr::eq(previous.current, current.current));
        pawn.update_gait(0.05);
        assert!(pawn.gait_transition.is_none());
        pawn.hurt_at = 1.0;
        pose(&pawn, &map.player_clips.hurt, 1.0);
        pawn.fell_at = Some(1.0);
        pose(&pawn, &map.player_deaths[1], 1.0);
        pawn.yaw = std::f32::consts::TAU - 0.04;
        pawn.capture_body();
        let origin = pawn.walker.position;
        pawn.yaw = 0.04;
        pawn.turn_body(true, 1.0 / 120.0);
        pawn.walker.position = origin + Vec3(12.0, 0.0, 0.0);
        let (midpoint, angle) = pawn.body_transform(0.5);
        assert_eq!(midpoint.0, origin.0 + 6.0);
        assert!(angle_delta(angle, 0.0).abs() < 0.001);

        pawn.capture_body();
        let start = pawn.body_yaw;
        pawn.yaw += 2.8;
        pawn.turn_body(false, 1.0 / 120.0);
        assert!(angle_delta(pawn.body_yaw, start).abs() < 0.04);
        for _ in 0..240 {
            let before = pawn.body_yaw;
            pawn.turn_body(false, 1.0 / 120.0);
            assert!(angle_delta(pawn.body_yaw, before).abs() <= 0.041);
        }
        assert!(angle_delta(pawn.yaw, pawn.body_yaw).abs() < 0.01);
    }

    #[test]
    #[ignore = "requires the local GOTY map"]
    fn bot_navigates_both_deck16_lifts_in_both_directions() {
        let mut map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        game.fighters[0].protected_until = f32::INFINITY;
        assert_eq!(map.movers.len(), 2);
        for index in 0..map.movers.len() {
            let lift = &map.movers[index];
            let exits: Vec<_> = map
                .lift_exits
                .iter()
                .filter(|exit| Some(exit.tag) == lift.tag)
                .map(|exit| exit.position)
                .collect();
            assert_eq!(exits.len(), 2);
            let home = exits
                .iter()
                .copied()
                .min_by(|a, b| a.2.total_cmp(&b.2))
                .unwrap();
            let away = exits
                .iter()
                .copied()
                .max_by(|a, b| a.2.total_cmp(&b.2))
                .unwrap();
            let bot = &mut game.fighters[1];
            bot.walker = Walker::spawn(&map.collision, home);
            for (from, to, stop) in [(home, away, LiftStop::Away), (away, home, LiftStop::Home)] {
                let position = game.fighters[1].walker.position;
                assert!(distance_squared(position, from) < 50.0_f32.powi(2));
                // Start with the platform at the far end so the bot must call it first.
                for _ in 0..300 {
                    map.movers[index].tick_many(
                        &mut map.collision,
                        &mut [],
                        1.0 / 60.0,
                        Some(stop),
                    );
                }
                assert!(map.movers[index].lift_at(stop));
                let route = game.navigation.next_step(&map.collision, position, to);
                assert!(
                    matches!(route, Some(Step::Lift(ride)) if ride.mover == index),
                    "{route:?}"
                );
                game.fighters[1].bot.goal = route;
                for _ in 0..720 {
                    game.step(&mut map, Command::default(), 1.0 / 60.0);
                    if game.fighters[1].bot.lift.is_none() && game.fighters[1].bot.goal.is_none() {
                        break;
                    }
                }
                let bot = &game.fighters[1];
                assert!(
                    bot.walker.grounded,
                    "{stop:?} {:?} vs {to:?}",
                    bot.walker.position
                );
                assert!(
                    distance_squared(bot.walker.position, to) < 50.0_f32.powi(2),
                    "bot failed to ride to {stop:?}: {:?}, destination {to:?}, lift at stop: {}",
                    bot.walker.position,
                    map.movers[index].lift_at(stop)
                );
            }
        }
    }

    #[test]
    #[ignore = "requires the local GOTY map"]
    fn route_through_a_portal_is_followed_by_the_actual_bot() {
        let data = std::fs::read("local/goty/Maps/CTF-Face.unr").unwrap();
        let package = Package::read(&data).unwrap();
        let mut map = Map::load(&package, None).unwrap();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 1,
                ..Rules::default()
            },
        );
        let (entry, exit) = crate::teleport::links(&map.teleporters)
            .find(|(from, to)| {
                matches!(
                    game.navigation.next_step(&map.collision, *from, *to),
                    Some(Step::Teleport(_))
                )
            })
            .expect("a portal route through the tower");
        game.fighters[0].protected_until = f32::INFINITY;
        let bot = &mut game.fighters[1];
        bot.walker = Walker::spawn(&map.collision, entry);
        bot.bot.goal = game.navigation.next_step(&map.collision, entry, exit);
        bot.bot.rethink_at = 2.0;
        game.step(&mut map, Command::default(), 1.0 / 60.0);
        let bot = &game.fighters[1];
        assert!(distance_squared(bot.walker.position, exit) < 35.0_f32.powi(2));
        assert!(bot.portal.is_some());
        let (before, yaw_before) = bot.body_transform(0.0);
        let (after, yaw_after) = bot.body_transform(1.0);
        assert!(
            distance_squared(before, after) < 0.001
                && angle_delta(yaw_after, yaw_before).abs() < 0.001
        );
        assert!(bot.bot.goal.is_none());
        let effects = game.teleports.visible(game.time).collect::<Vec<_>>();
        assert_eq!(effects.len(), 2);
        assert!(distance_squared(effects[0].0, entry) < 35.0_f32.powi(2));
        assert!(distance_squared(effects[1].0, exit) < 35.0_f32.powi(2));
        assert_eq!(
            game.teleports
                .visible(game.time + crate::teleport::BURST_TIME)
                .count(),
            0
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn overlord_bot_leaves_portal_overlap_before_reusing_it() {
        let path = std::path::Path::new("local/reference-client/Maps/AS-Overlord.unr");
        let bytes = std::fs::read(path).unwrap();
        let mut map = Map::load(&Package::read(&bytes).unwrap(), Some(path)).unwrap();
        let links: Vec<_> = crate::teleport::links(&map.teleporters).collect();
        let (entry, exit) = links
            .iter()
            .copied()
            .find(|&(entry, exit)| {
                exit.2 - entry.2 > 900.0
                    && links.iter().any(|&(back, home)| {
                        distance_squared(back, exit) < 1.0 && distance_squared(entry, home) < 1.0
                    })
            })
            .expect("a two-way portal between the bunker and the lower passage");
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::Assault,
                bots: 1,
                ..Rules::default()
            },
        );
        game.fighters[0].protected_until = f32::INFINITY;
        let bot = &mut game.fighters[1];
        bot.walker = Walker::spawn(&map.collision, entry);
        bot.bot.goal = Some(Step::Teleport(entry));
        bot.bot.rethink_at = 1.0;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        let bot = &mut game.fighters[1];
        assert!(distance_squared(bot.walker.position, exit) < 22.0_f32.powi(2));
        assert!(crate::teleport::clear_radius(&map.teleporters, bot.portal, exit).is_some());
        bot.bot.goal = Some(Step::Teleport(exit));
        bot.bot.rethink_at = game.time + 1.35;
        for _ in 0..(3 * 120) {
            game.step(&mut map, Command::default(), 1.0 / 120.0);
            if distance_squared(game.fighters[1].walker.position, entry) < 22.0_f32.powi(2) {
                return;
            }
        }
        panic!("bot did not leave and reenter the portal");
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn ctf_carrier_recovers_own_flag_after_it_falls() {
        let (mut map, _) = flight_fixture();
        let red = Vec3(-300.0, 0.0, 40.0);
        let blue = Vec3(300.0, 0.0, 40.0);
        map.flag_bases = [Some(red), Some(blue)];
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::CaptureTheFlag,
                bots: 1,
                ..Rules::default()
            },
        );
        game.fighters[0].walker.position = blue;
        game.fighters[1].walker.position = red;
        game.objectives.tick(&map, &mut game.fighters, 1.0);
        assert_eq!(game.flag_icon_states(), Some([1, 1]));
        game.fighters[1].capture_body();
        let (carried, carried_yaw, home) = game.flag_models(&map, 1.0)[0].unwrap();
        let (carrier, yaw) = game.fighters[1].body_transform(1.0);
        assert!(!home);
        let heading = Vec3(yaw.cos(), yaw.sin(), 0.0);
        let shaft = carried + heading * 24.0;
        assert_eq!(carried_yaw, yaw);
        assert!((shaft - carrier).dot(heading).abs() < 6.0);
        assert!(carried.2 > carrier.2);
        assert!(game.flag_models(&map, 1.0)[1].is_none());

        game.fighters[1].walker.position = Vec3(0.0, 0.0, 300.0);
        game.fighters[1].health = 0;
        game.objectives.tick(&map, &mut game.fighters, 1.25);
        assert_eq!(game.flag_icon_states(), Some([2, 1]));
        for _ in 0..240 {
            game.objectives
                .fall_dropped_flags(&map, 1.0 / 120.0, game.kill_z);
        }
        let (position, _, _) = game.flag_models(&map, 1.0)[0].unwrap();
        assert!((19.0..22.0).contains(&position.2), "{position:?}");
        let recovery = game
            .objectives
            .destination(&map, &game.fighters, 0)
            .unwrap();
        assert!(distance_squared(recovery, position) < 0.01);
        game.fighters[0].walker.position = Vec3(position.0, position.1, 39.2);
        game.objectives.tick(&map, &mut game.fighters, 3.25);
        assert_eq!(game.flag_icon_states(), Some([0, 1]));
        assert_eq!(game.fighters[0].stats.returns, 1);
        game.fighters[0].walker.position = red;
        game.objectives.tick(&map, &mut game.fighters, 3.5);
        assert_eq!(game.team_scores(), Some([1, 0]));

        game.fighters[0].walker.position = blue;
        game.objectives.tick(&map, &mut game.fighters, 4.0);
        assert_eq!(game.flag_icon_states(), Some([0, 1]));
        game.fighters[0].walker.position = Vec3(1100.0, 0.0, 10.0);
        game.fighters[0].health = 0;
        game.objectives.tick(&map, &mut game.fighters, 4.25);
        assert_eq!(game.flag_icon_states(), Some([0, 2]));
        for _ in 0..240 {
            game.objectives
                .fall_dropped_flags(&map, 1.0 / 120.0, -150.0);
        }
        assert_eq!(game.flag_icon_states(), Some([0, 0]));
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn niven_bot_crosses_water_and_reaches_the_flag_on_the_ramp() {
        let path = std::path::Path::new("local/reference-client/Maps/CTF-Niven.unr");
        let bytes = std::fs::read(path).unwrap();
        let mut map = Map::load(&Package::read(&bytes).unwrap(), Some(path)).unwrap();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::CaptureTheFlag,
                bots: 1,
                ..Rules::default()
            },
        );
        let start = map
            .start_teams
            .iter()
            .position(|team| *team == Some(0))
            .unwrap();
        game.fighters[0].health = 0;
        game.fighters[0].fell_at = Some(f32::INFINITY);
        game.fighters[1].team = Some(0);
        game.fighters[1].walker = Walker::spawn(&map.collision, map.starts[start].position);
        let mut swam = false;
        for _ in 0..(120 * 100) {
            game.step(&mut map, Command::default(), 1.0 / 120.0);
            let pos = game.fighters[1].walker.position;
            swam |= map.collision.regions.at(pos).water;
            if game.objectives.carries_flag(1) {
                assert!(swam && game.fighters[1].walker.grounded);
                return;
            }
        }
        panic!("bot did not reach the flag from the opposite base");
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn assault_bots_complete_overlord_attack_and_finish_the_match() {
        let path = std::path::Path::new("local/reference-client/Maps/AS-Overlord.unr");
        let bytes = std::fs::read(path).unwrap();
        let package = Package::read(&bytes).unwrap();
        let mut map = Map::load(&package, Some(path)).unwrap();
        let data = map.assault.as_ref().unwrap();
        let fort_index = |tag| {
            data.forts
                .iter()
                .position(|fort| fort.tag.and_then(|tag| package.name(tag).ok()) == Some(tag))
                .expect("authored objective")
        };
        let beachhead = fort_index("beachFS");
        let boiler = fort_index("killF1");
        let attacker_start = |index: usize| map.start_teams[index] == Some(1);
        let initial_starts: Vec<_> = map
            .starts
            .iter()
            .enumerate()
            .filter(|(i, start)| attacker_start(*i) && start.enabled)
            .map(|(i, _)| i)
            .collect();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                mode: Mode::Assault,
                bots: 5,
                ..Rules::default()
            },
        );
        game.fighters[0].protected_until = f32::INFINITY;
        let tick = 1.0 / 120.0;
        let mut reached_shore = [false; 2];
        let mut moved_to_boiler_spawns = false;
        let mut first_attack = None;
        for frame in 0..120 * 370 {
            game.step(&mut map, Command::default(), tick);
            let round = game.assault.as_ref().unwrap();
            if round.attack_team == 1 {
                let time = first_attack.expect("first attack completed before switching sides");
                assert_eq!(round.limit, time);
                if game.finished {
                    assert_eq!(game.team_scores().unwrap().into_iter().sum::<i16>(), 1);
                    return;
                }
                continue;
            }
            for (reached, attacker) in reached_shore
                .iter_mut()
                .zip(game.fighters[1..].iter().filter(|f| f.team == Some(0)))
            {
                // This line is north of both landing-craft doors.
                *reached |= attacker.health > 0 && attacker.walker.position.1 < 1600.0;
            }
            if frame == 120 * 20 {
                assert!(reached_shore.into_iter().all(|reached| reached));
            }
            if frame == 120 * 60 {
                assert!(
                    !round.active(beachhead),
                    "the attackers did not breach the beachhead"
                );
            }
            if !moved_to_boiler_spawns && !round.active(boiler) {
                assert!(!round.active(beachhead));
                assert!(initial_starts.iter().all(|&i| !map.starts[i].enabled));
                let spawn = game.choose_spawn(&map, 2, None);
                assert!(map.starts[spawn].enabled && map.start_teams[spawn] == Some(1));
                assert!(!initial_starts.contains(&spawn));
                moved_to_boiler_spawns = true;
            }
            if let Some(time) = round.conquered_at() {
                assert!(moved_to_boiler_spawns);
                assert_eq!(round.completed(), map.assault.as_ref().unwrap().forts.len());
                if first_attack.replace(time).is_none() {
                    println!("Overlord attack completed in {time:.2} seconds");
                }
            }
            if frame == 120 * 180 {
                assert!(
                    first_attack.is_some(),
                    "the attackers did not destroy the final objective"
                );
            }
        }
        panic!("the Overlord match did not finish");
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn audit_objective_bots() {
        assert!(audit_objective_maps(None) >= 36);
    }

    #[test]
    #[ignore = "requires the local reference-client maps"]
    fn facing_worlds_bots_complete_a_capture_after_crossing_the_ridge() {
        assert_eq!(audit_objective_maps(Some("CTF-Face.unr")), 1);
    }

    fn audit_objective_maps(only: Option<&str>) -> usize {
        let mut arenas: Vec<_> = std::fs::read_dir("local/reference-client/Maps")
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("unr"))
            })
            .collect();
        arenas.sort();
        let mut checked = 0;
        let mut stalled_regressions = Vec::new();
        for path in arenas {
            let name = path.file_name().and_then(|name| name.to_str()).unwrap();
            if only.is_some_and(|map| map != name) {
                continue;
            }
            let mode = match name.split_once('-') {
                Some((_, "Tutorial.unr")) => continue,
                Some(("CTF", _)) => Mode::CaptureTheFlag,
                Some(("AS", _)) => Mode::Assault,
                Some(("DOM", _)) => Mode::Domination,
                _ => continue,
            };
            checked += 1;
            let bytes = std::fs::read(&path).unwrap();
            let mut map = Map::load(&Package::read(&bytes).unwrap(), Some(&path)).unwrap();
            assert!(
                !map.reach_links.is_empty(),
                "{name} has no authored bot routes"
            );
            if name == "DOM-Sesmar.unr" {
                assert_eq!(map.control_points.len(), 3);
                assert!(
                    map.control_points
                        .iter()
                        .all(|point| !point.name.is_empty())
                );
                assert!(
                    map.objective_art
                        .control
                        .iter()
                        .all(|faces| !faces.is_empty())
                );
                assert!(map.objective_art.control_icons.iter().all(Option::is_some));
                assert!(map.objective_art.control_sound.is_some());
            }
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    mode,
                    bots: 5,
                    frag_limit: 3,
                    seconds: 120,
                    ..Rules::default()
                },
            );
            game.fighters[0].protected_until = f32::INFINITY;
            let mut carried = 0;
            let mut status = None;
            let mut by_half = [0; 2];
            let seconds = if mode == Mode::Assault { 240 } else { 220 };
            for _ in 0..(120 * seconds) {
                game.step(&mut map, Command::default(), 1.0 / 120.0);
                let current = game.flag_icon_states();
                if current != status && current.is_some_and(|states| states.contains(&1)) {
                    carried += 1;
                }
                status = current;
                if let Some(round) = &game.assault {
                    by_half[round.attack_team] = by_half[round.attack_team].max(round.completed());
                }
                if game.finished {
                    break;
                }
            }
            let deaths: u32 = game
                .fighters
                .iter()
                .map(|fighter| u32::from(fighter.deaths))
                .sum();
            println!(
                "{name}: finished={} time={:.1} scores={:?} carries={carried} forts={by_half:?} deaths={deaths}",
                game.finished,
                game.time,
                game.team_scores()
            );
            let progressed = match name {
                "CTF-Coret.unr"
                | "CTF-Cybrosis][.unr"
                | "CTF-Dreary.unr"
                | "CTF-EternalCave.unr"
                | "CTF-Face.unr"
                | "CTF-Face][.unr"
                | "CTF-Gauntlet.unr"
                | "CTF-Hydro16.unr"
                | "CTF-November.unr" => {
                    carried > 0
                        && game.finished
                        && game
                            .team_scores()
                            .unwrap()
                            .into_iter()
                            .any(|score| score > 0)
                }
                "AS-Frigate.unr" => game.finished && by_half == [3, 3],
                "AS-OceanFloor.unr" => by_half.into_iter().any(|objectives| objectives >= 2),
                "CTF-Niven.unr" => carried > 0,
                "DOM-Sesmar.unr" => {
                    game.finished
                        && game
                            .team_scores()
                            .unwrap()
                            .into_iter()
                            .any(|score| score >= 3)
                }
                _ => true,
            };
            if !progressed {
                stalled_regressions.push(name.to_owned());
            }
        }
        assert!(stalled_regressions.is_empty(), "{stalled_regressions:?}");
        checked
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn objective_bots_escape_failed_waypoints_on_face_and_frigate() {
        for (name, mode) in [
            ("CTF-Face.unr", Mode::CaptureTheFlag),
            ("AS-Frigate.unr", Mode::Assault),
        ] {
            let path = std::path::Path::new("local/reference-client/Maps").join(name);
            let bytes = std::fs::read(&path).unwrap();
            let mut map = Map::load(&Package::read(&bytes).unwrap(), Some(&path)).unwrap();
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    mode,
                    bots: 3,
                    ..Rules::default()
                },
            );
            game.fighters[0].protected_until = f32::INFINITY;
            let origins: Vec<_> = game
                .fighters
                .iter()
                .map(|fighter| fighter.walker.position)
                .collect();
            let mut traveled = vec![0.0f32; origins.len()];
            for _ in 0..720 {
                game.step(&mut map, Command::default(), 1.0 / 120.0);
                for (id, fighter) in game.fighters.iter().enumerate().skip(1) {
                    if fighter.deaths == 0 {
                        traveled[id] = traveled[id]
                            .max(distance_squared(origins[id], fighter.walker.position).sqrt());
                    }
                }
            }
            assert!(
                traveled
                    .iter()
                    .skip(1)
                    .filter(|&&distance| distance > 120.0)
                    .count()
                    >= 2,
                "{name}: {traveled:?}"
            );
        }
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn death_camera_tracks_the_local_body_until_the_player_respawns() {
        let (mut map, mut game) = flight_fixture();
        game.time = 2.0;
        game.apply_hit(
            &map,
            Hit {
                point: None,
                kind: HitKind::Impact,
                victim: 0,
                owner: Some(1),
                damage: 100,
                impulse: Vec3::default(),
                bypass_armor: true,
            },
            &mut SoundEvents::default(),
        );
        let body = game.fighters[0].walker.position;
        let view = game.render_view(&map, 1.0);
        let delta = body - view.position;
        assert!(delta.dot(delta) > 80.0_f32.powi(2));
        assert!(unit(delta).dot(view.look_direction()) > 0.99);
        assert!(game.fighters[0].pose(&map, 0, game.time).is_some());
        game.time += RESPAWN_DELAY;
        game.step(&mut map, Command::default(), 1.0 / 120.0);
        assert!(game.fighters[0].fell_at.is_none());
        let eye = game.fighters[0].camera(&map).position;
        assert!(distance_squared(eye, game.player_view(&map).position) < 0.01);
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn local_game_can_run_alone_with_both_limits_disabled() {
        let (mut map, _) = flight_fixture();
        let mut game = Match::new(
            &map,
            0,
            Rules {
                bots: 0,
                frag_limit: 0,
                seconds: 0,
                ..Rules::default()
            },
        );
        assert_eq!(game.fighters.len(), 1);
        game.step(&mut map, Command::default(), 1.0 / 60.0);
        assert!(!game.finished && !game.overtime);
        assert!(!game.fighters[0].walker.position.2.is_nan());
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn offline_bots_complete_a_match_and_can_play_again() {
        let mut map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 4,
                frag_limit: 1,
                seconds: 120,
                ..Rules::default()
            },
        );
        game.fighters[0].protected_until = f32::INFINITY;
        let starts: Vec<_> = game.fighters.iter().map(|fighter| fighter.spawn).collect();
        let mut distinct = starts.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), starts.len());
        for _ in 0..(120 * 60 + 1) {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
            if game.finished {
                break;
            }
        }
        assert!(game.finished);
        assert!(
            game.remaining() > 0,
            "the frag limit should end the match first"
        );
        assert!(
            game.fighters.iter().skip(1).any(|bot| bot.score > 0),
            "bots must fight and score without player input"
        );
        assert!(
            game.fighters.iter().skip(1).any(|bot| bot.deaths > 0),
            "bots must be able to kill one another"
        );
        #[cfg(windows)]
        {
            let camera = game.player_view(&map);
            let mut frame = crate::render::Frame::new();
            frame.draw_deathmatch(&map, &camera, &game, 90.0, 1.0, false);
            let scene = frame.pixels.clone();
            crate::hud::Hud::new().draw_deathmatch(&mut frame, &game, &map, false, false, "");
            let center = frame.width * (frame.height / 2) + frame.width / 2;
            let panel = frame.width * (frame.height / 2) + frame.width / 6;
            assert_ne!(
                frame.pixels[panel], scene[panel],
                "the results panel covers the scene"
            );
            assert_eq!(
                frame.pixels[center], scene[center],
                "results leave the winner visible"
            );
        }
        let old_time = game.time;
        game.step(&mut map, Command::default(), 1.0);
        assert_eq!(game.time, old_time);
        game.step(
            &mut map,
            Command {
                restart: true,
                ..Command::default()
            },
            1.0 / 60.0,
        );
        assert!(!game.finished);
        assert_eq!(game.remaining(), 120);
        #[cfg(windows)]
        {
            let mut frame = crate::render::Frame::new();
            let camera = game.player_view(&map);
            frame.draw_deathmatch(&map, &camera, &game, 90.0, 1.0, true);
            let scene = frame.pixels.clone();
            crate::hud::Hud::new().draw_deathmatch(&mut frame, &game, &map, true, true, "");
            let center = frame.width * (frame.height / 2) + frame.width / 2;
            assert_ne!(frame.pixels[center], scene[center]);
            let corner = [16, 8, 0].into_iter().fold(0, |pixel, shift| {
                let channel = (scene[0] >> shift) & 255;
                pixel
                    | ((channel as f32 * (1.0 - crate::hud::SCOREBOARD_SCENE_DIM)) as u32) << shift
            });
            assert_eq!(frame.pixels[0], corner, "live standings dim the scene");
        }
        assert!(
            game.fighters
                .iter()
                .all(|fighter| fighter.score == 0 && fighter.deaths == 0)
        );
        assert!(game.bolts.is_empty() && game.traces.is_empty());
        assert!(
            map.props
                .iter()
                .zip(&game.initial_props)
                .all(|(prop, &visible)| prop.visible == visible)
        );
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn regulation_clock_keeps_real_time_through_slow_motion_and_long_frames() {
        let (mut map, _) = flight_fixture();
        for mode in [Mode::Deathmatch, Mode::CaptureTheFlag] {
            let mut game = Match::new(
                &map,
                0,
                Rules {
                    mode,
                    bots: 0,
                    seconds: 2,
                    ..Rules::default()
                },
            )
            .with_preview(&map);
            let mut clock = Timestep::default();
            let mut advance = |game: &mut Match, command, elapsed| {
                clock.advance_at_speed(game, &mut map, command, [false; 2], false, elapsed, 0.5);
            };
            advance(&mut game, Command::default(), 3.0);
            assert!(game.waiting_to_start());
            assert_eq!(game.remaining(), 2);
            advance(
                &mut game,
                Command {
                    primary: true,
                    ..Command::default()
                },
                1.0 / 60.0,
            );
            assert!(!game.waiting_to_start());
            assert_eq!(game.elapsed(), 0.0);
            if mode == Mode::CaptureTheFlag {
                game.objectives.scores = [1, 0];
            }
            advance(&mut game, Command::default(), 1.0);
            assert_eq!(game.remaining(), 1);
            assert!(!game.finished);
            advance(&mut game, Command::default(), 1.0);
            assert_eq!(game.remaining(), 0);
            assert!(game.finished);
            assert_eq!(game.winner(), Some(0));
            assert!(game.time < 0.6);
        }
    }

    #[test]
    #[ignore = "requires local GOTY data"]
    fn match_credits_a_dead_shooter_and_handles_self_damage_and_time_limit() {
        let mut map = arena();
        let mut game = Match::new(
            &map,
            6,
            Rules {
                bots: 2,
                frag_limit: 10,
                seconds: 5,
                ..Rules::default()
            },
        );
        game.time = 2.0;
        game.clock_time = 2.0;
        let mut sounds = SoundEvents::default();
        let hit = |victim, owner| Hit {
            point: None,
            kind: HitKind::Impact,
            bypass_armor: false,
            victim,
            owner: Some(owner),
            damage: 1000,
            impulse: Vec3::default(),
        };
        game.apply_hit(&map, hit(0, 0), &mut sounds);
        assert_eq!(game.fighters[0].score, -1);
        game.fighters[1].health = 30;
        game.bolts.push(Bolt {
            owner: 0,
            position: game.fighters[1].walker.position,
            velocity: Vec3(1250.0, 0.0, 0.0),
            born: game.time,
            expires: game.time + 2.0,
            pilot: None,
            next_trail: 0.0,
            gel: None,
            gel_trigger: None,
            flight_audio: None,
            seeking: None,
            payload: ProjectilePayload {
                kind: super::super::ordnance::Kind::Rocket,
                damage: 85,
                blast: 190.0,
                gravity: 0.0,
                rebounds: 0,
                scale: 1.0,
            },
        });
        game.step(&mut map, Command::default(), 1.0 / 60.0);
        assert!(game.bolts.is_empty());
        assert_eq!(game.fighters[0].score, 0);
        assert_eq!(game.fighters[1].deaths, 1);
        for _ in 0..85 {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
        }
        assert!(game.fighters[0].health > 0 && game.fighters[1].health > 0);
        assert_eq!(game.fighters[0].weapon, Weapon::Enforcer);
        assert_eq!(game.fighters[1].deaths, 1);
        for _ in 0..130 {
            game.step(&mut map, Command::default(), 1.0 / 60.0);
        }
        assert!(!game.finished && game.overtime);
        assert_eq!(game.remaining(), 0);
        assert!(game.result_camera(&map).is_none());
        game.time += 3.1;
        assert_eq!(game.announcement(), Some("SUDDEN DEATH"));
        let before_score = game.fighters[0].score;
        game.fighters[1].protected_until = 0.0;
        game.apply_hit(&map, hit(1, 0), &mut sounds);
        assert_eq!(game.fighters[0].score, before_score + 1);
        game.step(&mut map, Command::default(), 1.0 / 60.0);
        assert!(game.finished);
        assert_eq!(game.winner(), Some(0));
        assert_eq!(game.remaining(), 0);
    }
}
