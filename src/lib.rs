//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! Right-clicking with the Withering Scythe starts a chain pull: the nearest
//! living mob in a narrow cone ahead of the player is pulled toward the
//! player's eyes for up to 40 ticks (2 seconds), stopping when it gets within
//! 1.5 blocks or dies. The chain has a 5 second cooldown and only starts when
//! it finds a target.
//!
//! The effects are drawn by the client as engine world geometry (unlit lines
//! and quads submitted from `submit_custom_geometry`), not as vanilla
//! particles, so they are not dropped when a launcher's low-performance mode
//! culls particles: a sagging chain line from the hand to the mob, two loops
//! of chain links on the ground under the player, and a white slash crescent
//! that sweeps out ahead of the player as the chain fires.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::ops::ControlFlow;
use std::sync::Mutex;

use mod_api::{
    ClientHost, CriticalHitEvent, EntityRef, Flow, Host, HostSide, Hooks, LevelTickPostEvent,
    RightClickItemEvent, SoundSource, SubmitCustomGeometryEvent, WorldDepth, WorldLine, WorldQuad,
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
/// Sound played when the chain fires.
const CHAIN_SOUND_START: &str = "minecraft:block.chain.break";
/// Sound played when the chain reaches the mob.
const CHAIN_SOUND_HIT: &str = "minecraft:block.chain.hit";

/// Packed 0xAARRGGBB colour of the chain lines (near-black purple).
const CHAIN_COLOR: u32 = 0xFF2B_2433;
/// Width of a chain line in pixels.
const CHAIN_WIDTH: f32 = 3.5;
/// Number of segments the sagging chain line is split into.
const CHAIN_SEGMENTS: usize = 10;
/// How far the chain line sags at its middle, as a fraction of its length.
const CHAIN_SAG: f64 = 0.09;
/// Radius of the outer ground chain loop, in blocks.
const RING_RADIUS: f64 = 2.6;
/// Radius of the inner ground chain loop, in blocks.
const RING_INNER_RADIUS: f64 = 1.5;
/// Number of links drawn around each ground loop.
const RING_LINKS: usize = 32;
/// Fraction of each link slot that is drawn; the rest is the gap.
const RING_FILL: f64 = 0.72;
/// Height above the player's feet for the ground loop, in blocks.
const RING_LIFT: f64 = 0.04;
/// Ticks the slash crescent stays up.
const SLASH_TICKS: i64 = 7;
/// Half-angle the slash crescent sweeps, in degrees.
const SLASH_HALF_ANGLE: f64 = 55.0;
/// Number of quads the slash crescent is built from.
const SLASH_PIECES: usize = 12;
/// Innermost radius of the slash crescent, in blocks.
const SLASH_INNER: f64 = 1.7;
/// Extra radius at the middle of the slash crescent (its bulge), in blocks.
const SLASH_BULGE: f64 = 1.5;
/// Thickness of the slash crescent at its middle, in blocks.
const SLASH_THICKNESS: f64 = 0.9;
/// 0xRRGGBB colour of the slash crescent (white; alpha fades over its life).
const SLASH_RGB: u32 = 0x00FF_FFFF;

struct Pull {
    owner_entity: EntityRef,
    target: EntityRef,
    ticks_left: i32,
}

/// The client's copy of the chain effect, started by its own right-click.
struct ClientFx {
    target: EntityRef,
    start_time: Option<i64>,
}

struct State {
    pull: Option<Pull>,
    cooldowns: Vec<(u128, i32)>,
    fx: Option<ClientFx>,
}

const fn new_state() -> State {
    State {
        pull: None,
        cooldowns: Vec::new(),
        fx: None,
    }
}

static STATE: Mutex<State> = Mutex::new(new_state());

fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Vanilla look vector from yaw and pitch (degrees).
fn look_vector(rot: &[f32]) -> [f64; 3] {
    let (sin_yaw, cos_yaw) = rot[0].to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = rot[1].to_radians().sin_cos();
    let (sin_yaw, cos_yaw) = (sin_yaw as f64, cos_yaw as f64);
    let (sin_pitch, cos_pitch) = (sin_pitch as f64, cos_pitch as f64);
    [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch]
}

/// Whether `pos` is in range and inside the forward cone from `eye` along `look`.
fn in_chain_cone(eye: [f64; 3], look: [f64; 3], pos: [f64; 3]) -> (bool, f64) {
    let dx = pos[0] - eye[0];
    let dy = pos[1] - eye[1];
    let dz = pos[2] - eye[2];
    let dist = (dx * dx + dy * dy + dz * dz).sqrt();
    if dist > CHAIN_RANGE || dist <= 0.0 {
        return (false, dist);
    }
    let dot = (dx * look[0] + dy * look[1] + dz * look[2]) / dist;
    (dot >= CHAIN_CONE_DOT, dist)
}

/// Server-side target pick: nearest living non-player mob in the cone.
fn server_chain_target(host: &dyn Host, me: EntityRef, eye: [f64; 3], look: [f64; 3]) -> Option<EntityRef> {
    let level = me.level(host)?;
    let min = [eye[0] - CHAIN_RANGE, eye[1] - CHAIN_RANGE, eye[2] - CHAIN_RANGE];
    let max = [eye[0] + CHAIN_RANGE, eye[1] + CHAIN_RANGE, eye[2] + CHAIN_RANGE];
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
        let (inside, dist) = in_chain_cone(eye, look, pos);
        if !inside {
            return ControlFlow::Continue(());
        }
        if best.map_or(true, |(_, d)| dist < d) {
            best = Some((entity, dist));
        }
        ControlFlow::Continue(())
    });
    best.map(|(entity, _)| entity)
}

/// Client-side target pick for the visual: nearest living mob in the cone.
fn client_chain_target(host: &dyn Host, me: EntityRef, eye: [f64; 3], look: [f64; 3]) -> Option<EntityRef> {
    let level = me.level(host)?;
    let min = [eye[0] - CHAIN_RANGE, eye[1] - CHAIN_RANGE, eye[2] - CHAIN_RANGE];
    let max = [eye[0] + CHAIN_RANGE, eye[1] + CHAIN_RANGE, eye[2] + CHAIN_RANGE];
    let mut best: Option<(EntityRef, f64)> = None;
    let _ = level.visit_entities_in(host, min, max, &mut |entity| {
        if entity == me || entity.is_alive(host) != Some(true) {
            return ControlFlow::Continue(());
        }
        let Some(pos) = entity.position(host) else {
            return ControlFlow::Continue(());
        };
        let (inside, dist) = in_chain_cone(eye, look, pos);
        if !inside {
            return ControlFlow::Continue(());
        }
        if best.map_or(true, |(_, d)| dist < d) {
            best = Some((entity, dist));
        }
        ControlFlow::Continue(())
    });
    best.map(|(entity, _)| entity)
}

/// Push one loop of chain links on the ground as short line segments.
fn push_ring(lines: &mut Vec<WorldLine>, feet: [f64; 3], radius: f64, phase: f64) {
    let step = TAU / RING_LINKS as f64;
    for i in 0..RING_LINKS {
        let a0 = i as f64 * step + phase;
        let a1 = a0 + step * RING_FILL;
        let p0 = [
            feet[0] + radius * a0.cos(),
            feet[1] + RING_LIFT,
            feet[2] + radius * a0.sin(),
        ];
        let p1 = [
            feet[0] + radius * a1.cos(),
            feet[1] + RING_LIFT,
            feet[2] + radius * a1.sin(),
        ];
        lines.push(WorldLine::new(p0, p1, CHAIN_COLOR, CHAIN_WIDTH, WorldDepth::Tested));
    }
}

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
        match host {
            HostSide::Server(server) => {
                let host: &dyn Host = &*server;
                if event.click.stack.item().id(host) != Some(ITEM_ID) {
                    return Flow::Continue;
                }
                let owner = event.click.player;
                let mut state = lock();
                if state.pull.is_some() || state.cooldowns.iter().any(|(u, t)| *u == owner && *t > 0) {
                    return Flow::Continue;
                }
                let Some(player) = host.player(owner) else {
                    return Flow::Continue;
                };
                let me = player.entity();
                let (Some(eye), Some(rot)) = (me.eye_position(host), me.rotation(host)) else {
                    return Flow::Continue;
                };
                let look = look_vector(&rot);
                let Some(target) = server_chain_target(host, me, eye, look) else {
                    return Flow::Continue;
                };
                let Some(level) = me.level(host) else {
                    return Flow::Continue;
                };
                if let Some(pos) = target.position(host) {
                    let _ = level.play_sound(
                        server,
                        CHAIN_SOUND_START,
                        pos,
                        SoundSource::Players,
                        1.0,
                        1.2,
                        None,
                    );
                }
                state.pull = Some(Pull {
                    owner_entity: me,
                    target,
                    ticks_left: CHAIN_HOLD_TICKS,
                });
                state.cooldowns.push((owner, CHAIN_COOLDOWN_TICKS));
                Flow::Continue
            }
            HostSide::Client(client) => {
                let host: &dyn Host = &*client;
                if event.click.stack.item().id(host) != Some(ITEM_ID) {
                    return Flow::Continue;
                }
                let Some(me) = client.camera_entity() else {
                    return Flow::Continue;
                };
                let (Some(eye), Some(rot)) = (me.eye_position(host), me.rotation(host)) else {
                    return Flow::Continue;
                };
                let look = look_vector(&rot);
                let Some(target) = client_chain_target(host, me, eye, look) else {
                    return Flow::Continue;
                };
                lock().fx = Some(ClientFx {
                    target,
                    start_time: None,
                });
                Flow::Continue
            }
        }
    }

    /// Each server level tick: update the chain cooldown and pull the held mob.
    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let _ = event;
        let HostSide::Server(server) = host else {
            return;
        };
        let mut state = lock();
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
        let level = target.level(host);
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
        if dist <= CHAIN_STOP_DISTANCE {
            if let Some(level) = level {
                let _ = level.play_sound(
                    server,
                    CHAIN_SOUND_HIT,
                    pos,
                    SoundSource::Players,
                    1.0,
                    1.0,
                    None,
                );
            }
            state.pull = None;
            return;
        }
        if dist > CHAIN_RANGE * 2.0 || dist <= 0.0 {
            state.pull = None;
            return;
        }
        let inv = 1.0 / dist;
        let speed = (dist * 0.08).clamp(0.05, PULL_SPEED_MAX);
        let velocity = [dx * inv * speed, dy * inv * speed, dz * inv * speed];
        let _ = target.set_delta_movement(server, velocity);
        let _ = target.sync_velocity(server);
    }

    /// Each client frame: draw the chain line, the ground chain loops and the slash crescent.
    fn submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
        let h: &dyn Host = host;
        let view = event.view;
        let game_time = view.game_time;
        let (target, age) = {
            let mut state = lock();
            let Some(fx) = state.fx.as_mut() else {
                return;
            };
            let start = *fx.start_time.get_or_insert(game_time);
            let age = game_time - start;
            let target = fx.target;
            if age < 0 || age > CHAIN_HOLD_TICKS as i64 {
                state.fx = None;
                return;
            }
            (target, age)
        };
        if target.is_alive(h) != Some(true) {
            lock().fx = None;
            return;
        }
        let Some(target_pos) = target.position(h) else {
            lock().fx = None;
            return;
        };
        let Some(owner) = host.camera_entity() else {
            return;
        };
        let (Some(eye), Some(feet)) = (owner.eye_position(h), owner.position(h)) else {
            return;
        };
        let fwd = view.camera_forward();
        let fwd = [fwd[0] as f64, fwd[1] as f64, fwd[2] as f64];
        let mut lines: Vec<WorldLine> = Vec::with_capacity(CHAIN_SEGMENTS + RING_LINKS * 2);
        // Chain line from the hand to the mob's chest, sagging in the middle.
        let hand = [
            eye[0] + fwd[0] * 0.45,
            eye[1] + fwd[1] * 0.45 - 0.25,
            eye[2] + fwd[2] * 0.45,
        ];
        let end = [target_pos[0], target_pos[1] + 1.0, target_pos[2]];
        let dx = end[0] - hand[0];
        let dy = end[1] - hand[1];
        let dz = end[2] - hand[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        let sag = dist * CHAIN_SAG;
        let mut prev = hand;
        for i in 1..=CHAIN_SEGMENTS {
            let t = i as f64 / CHAIN_SEGMENTS as f64;
            let p = [
                hand[0] + dx * t,
                hand[1] + dy * t - sag * 4.0 * t * (1.0 - t),
                hand[2] + dz * t,
            ];
            lines.push(WorldLine::new(prev, p, CHAIN_COLOR, CHAIN_WIDTH, WorldDepth::Tested));
            prev = p;
        }
        // Two loops of chain links on the ground under the player.
        push_ring(&mut lines, feet, RING_RADIUS, 0.0);
        push_ring(&mut lines, feet, RING_INNER_RADIUS, FRAC_PI_2);
        let _ = event.draw.lines(&lines);
        // White slash crescent sweeping out ahead of the player as the chain fires.
        if age < SLASH_TICKS {
            let fade = 1.0 - age as f64 / SLASH_TICKS as f64;
            let alpha = (fade * 210.0).clamp(0.0, 255.0) as u32;
            let color = (alpha << 24) | SLASH_RGB;
            let hlen = (fwd[0] * fwd[0] + fwd[2] * fwd[2]).sqrt();
            if hlen > 1e-4 {
                let fx = fwd[0] / hlen;
                let fz = fwd[2] / hlen;
                let (rx, rz) = (-fz, fx);
                let base = [eye[0], eye[1] - 0.35, eye[2]];
                let half = SLASH_HALF_ANGLE.to_radians();
                let mut quads: Vec<WorldQuad> = Vec::with_capacity(SLASH_PIECES);
                for i in 0..SLASH_PIECES {
                    let t0 = i as f64 / SLASH_PIECES as f64;
                    let t1 = (i + 1) as f64 / SLASH_PIECES as f64;
                    let a0 = -half + 2.0 * half * t0;
                    let a1 = -half + 2.0 * half * t1;
                    let s0 = (PI * t0).sin();
                    let s1 = (PI * t1).sin();
                    let o0 = SLASH_INNER + SLASH_BULGE * s0;
                    let o1 = SLASH_INNER + SLASH_BULGE * s1;
                    let i0 = o0 - SLASH_THICKNESS * s0;
                    let i1 = o1 - SLASH_THICKNESS * s1;
                    let d0 = [fx * a0.cos() + rx * a0.sin(), fz * a0.cos() + rz * a0.sin()];
                    let d1 = [fx * a1.cos() + rx * a1.sin(), fz * a1.cos() + rz * a1.sin()];
                    let p_in0 = [base[0] + d0[0] * i0, base[1], base[2] + d0[1] * i0];
                    let p_out0 = [base[0] + d0[0] * o0, base[1], base[2] + d0[1] * o0];
                    let p_out1 = [base[0] + d1[0] * o1, base[1], base[2] + d1[1] * o1];
                    let p_in1 = [base[0] + d1[0] * i1, base[1], base[2] + d1[1] * i1];
                    quads.push(WorldQuad::new(
                        [p_in0, p_out0, p_out1, p_in1],
                        color,
                        WorldDepth::Tested,
                    ));
                }
                let _ = event.draw.quads(&quads);
            }
        }
    }
}
