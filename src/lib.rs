//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! Right-clicking with the Withering Scythe starts a chain pull: the nearest
//! living mob in a narrow cone ahead of the player is pulled toward the
//! player's eyes for up to 40 ticks (2 seconds), stopping when it gets within
//! 1.5 blocks or dies. The chain has a 5 second cooldown and only starts when
//! it finds a target.

use std::ops::ControlFlow;
use std::sync::Mutex;

use mod_api::{
    CriticalHitEvent, EntityRef, Flow, Host, HostSide, Hooks, LevelTickPostEvent,
    RightClickItemEvent,
};

const ITEM_ID: &str = "scythe:withering_scythe";
/// Reach of the chain, in blocks.
const CHAIN_RANGE: f64 = 16.0;
/// cos(30 degrees): half-angle of the forward cone the target must be in.
const CHAIN_CONE_DOT: f64 = 0.866_025_4;
/// How long the target is held, in ticks (2 seconds).
const CHAIN_HOLD_TICKS: i32 = 40;
/// Cooldown after a chain fires, in ticks (5 seconds).
const CHAIN_COOLDOWN_TICKS: i32 = 100;
/// The pull stops once the mob is this close to the player's eyes.
const CHAIN_STOP_DISTANCE: f64 = 1.5;
/// Fastest pull speed, blocks per tick.
const PULL_SPEED_MAX: f64 = 0.8;

struct Pull {
    owner_entity: EntityRef,
    target: EntityRef,
    ticks_left: i32,
}

struct State {
    pull: Option<Pull>,
    cooldowns: Vec<(u128, i32)>,
}

const fn new_state() -> State {
    State {
        pull: None,
        cooldowns: Vec::new(),
    }
}

static STATE: Mutex<State> = Mutex::new(new_state());

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    /// Melee crits on living targets. Left unchanged for now.
    fn critical_hit(&self, host: HostSide<'_>, event: &mut CriticalHitEvent<'_>) {
        let _ = (host, event);
    }

    /// Right-click with the Withering Scythe: chain the nearest mob in the cone ahead.
    fn right_click_item(&self, host: HostSide<'_>, event: &mut RightClickItemEvent<'_>) -> Flow {
        let HostSide::Server(server) = host else {
            return Flow::Continue;
        };
        let host: &dyn Host = &*server;
        if event.click.stack.item().id(host) != Some(ITEM_ID) {
            return Flow::Continue;
        }
        let owner = event.click.player;
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if state.pull.is_some() || state.cooldowns.iter().any(|(u, t)| *u == owner && *t > 0) {
            return Flow::Continue;
        }
        let Some(player) = host.player(owner) else {
            return Flow::Continue;
        };
        let me = player.entity();
        let Some(eye) = me.eye_position(host) else {
            return Flow::Continue;
        };
        let Some(rot) = me.rotation(host) else {
            return Flow::Continue;
        };
        let Some(level) = me.level(host) else {
            return Flow::Continue;
        };
        let (sin_yaw, cos_yaw) = rot[0].to_radians().sin_cos();
        let (sin_pitch, cos_pitch) = rot[1].to_radians().sin_cos();
        let (sin_yaw, cos_yaw) = (sin_yaw as f64, cos_yaw as f64);
        let (sin_pitch, cos_pitch) = (sin_pitch as f64, cos_pitch as f64);
        // Vanilla look vector from yaw and pitch.
        let look = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch];
        let min = [
            eye[0] - CHAIN_RANGE,
            eye[1] - CHAIN_RANGE,
            eye[2] - CHAIN_RANGE,
        ];
        let max = [
            eye[0] + CHAIN_RANGE,
            eye[1] + CHAIN_RANGE,
            eye[2] + CHAIN_RANGE,
        ];
        let mut best: Option<(EntityRef, f64)> = None;
        let _ = level.visit_entities_in(host, min, max, &mut |entity| {
            if entity == me || entity.is_alive(host) != Some(true) {
                return ControlFlow::Continue(());
            }
            let Some(living) = host.living(entity) else {
                return ControlFlow::Continue(());
            };
            if living.player(host).is_some() {
                return ControlFlow::Continue(());
            }
            let Some(pos) = entity.position(host) else {
                return ControlFlow::Continue(());
            };
            let dx = pos[0] - eye[0];
            let dy = pos[1] - eye[1];
            let dz = pos[2] - eye[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist > CHAIN_RANGE || dist <= 0.0 {
                return ControlFlow::Continue(());
            }
            let dot = (dx * look[0] + dy * look[1] + dz * look[2]) / dist;
            if dot < CHAIN_CONE_DOT {
                return ControlFlow::Continue(());
            }
            if best.map_or(true, |(_, d)| dist < d) {
                best = Some((entity, dist));
            }
            ControlFlow::Continue(())
        });
        let Some((target, _)) = best else {
            return Flow::Continue;
        };
        state.pull = Some(Pull {
            owner_entity: me,
            target,
            ticks_left: CHAIN_HOLD_TICKS,
        });
        state.cooldowns.push((owner, CHAIN_COOLDOWN_TICKS));
        Flow::Continue
    }

    /// Each server level tick: update the chain cooldown and pull the held mob.
    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let _ = event;
        let HostSide::Server(server) = host else {
            return;
        };
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        state.cooldowns.retain_mut(|(_, t)| {
            *t -= 1;
            *t > 0
        });
        if let Some(p) = state.pull.as_mut() {
            p.ticks_left -= 1;
        }
        let Some((target, owner_entity, ticks_left)) = state
            .pull
            .as_ref()
            .map(|p| (p.target, p.owner_entity, p.ticks_left))
        else {
            return;
        };
        if ticks_left <= 0 {
            state.pull = None;
            return;
        }
        let host: &dyn Host = &*server;
        let alive = target.is_alive(host) == Some(true);
        let (Some(pos), Some(eye)) = (target.position(host), owner_entity.eye_position(host)) else {
            state.pull = None;
            return;
        };
        if !alive {
            state.pull = None;
            return;
        }
        let dx = eye[0] - pos[0];
        let dy = eye[1] - pos[1];
        let dz = eye[2] - pos[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        if dist <= CHAIN_STOP_DISTANCE || dist > CHAIN_RANGE * 2.0 || dist <= 0.0 {
            state.pull = None;
            return;
        }
        let inv = 1.0 / dist;
        let speed = (dist * 0.08).clamp(0.05, PULL_SPEED_MAX);
        let velocity = [dx * inv * speed, dy * inv * speed, dz * inv * speed];
        let _ = target.set_delta_movement(server, velocity);
        let _ = target.sync_velocity(server);
    }
}
