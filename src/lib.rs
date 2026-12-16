//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! Right-clicking with the Withering Scythe starts a chain pull: the nearest
//! living mob in a narrow cone ahead of the player is pulled toward the
//! player's eyes for up to 40 ticks (2 seconds), stopping when it gets within
//! 1.5 blocks or dies. Every cast is its own pull: recasting while an earlier
//! chain is still live opens another seal and starts another pull, and each
//! seal and chain closes on its own timer.
//!
//! Effects are drawn by the client as engine world geometry (unlit lines and
//! quads submitted from `submit_custom_geometry`), not vanilla particles, so
//! a launcher's low-performance particle setting does not cull them:
//!
//! * each cast opens a purple magic seal (jagged cracked outer band with
//!   outward wisps and a smoky haze, rune ring, glowing rings, white
//!   branching glyphs, white orb with a lavender bloom) at a random x/y/z
//!   spot behind the player's back, and it stays where it spawned while its
//!   chain is live,
//! * the chain shoots out of that seal in a slight curve toward the mob,
//!   straightens when it attaches, and retracts back into the seal as the
//!   seal shrinks and fades once the chain ends.

use std::f64::consts::TAU;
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
/// The pull stops once the mob is this close to the player's eyes.
const CHAIN_STOP_DISTANCE: f64 = 1.5;
/// Fastest pull speed, blocks per tick.
const PULL_SPEED_MAX: f64 = 0.8;
/// Sound played when the chain fires.
const CHAIN_SOUND_START: &str = "minecraft:block.chain.break";
/// Sound played when the chain reaches the mob.
const CHAIN_SOUND_HIT: &str = "minecraft:block.chain.hit";

/// 0xAARRGGBB colours.
const COLOR_CHAIN: u32 = 0xFF2A_2140;
const COLOR_SEAL: u32 = 0xFFB0_7CFF;
const COLOR_SEAL_DIM: u32 = 0xFF7E_57C2;
const COLOR_GLYPH: u32 = 0xFFF3_EAFF;
const COLOR_ORB: u32 = 0xFFFF_FFFF;

/// Ticks the chain takes to shoot out to the target in a curve.
const EXTEND_TICKS: i64 = 6;
/// Lateral bulge of the curving chain at its middle, as a fraction of its length.
const CHAIN_CURVE_LATERAL: f64 = 0.10;
/// Downward droop of the curving chain at its middle, as a fraction of its length.
const CHAIN_CURVE_DROOP: f64 = 0.06;
/// Radius of the portal seal, in blocks.
const BACK_SEAL_RADIUS: f64 = 0.95;
/// Nearest distance behind the player where a seal can open, in blocks.
const SEAL_SPAWN_MIN_BACK: f64 = 1.1;
/// Farthest distance behind the player where a seal can open, in blocks.
const SEAL_SPAWN_MAX_BACK: f64 = 3.4;
/// Sideways spread of the spawn to either side, as a fraction of its distance back.
const SEAL_SPAWN_SIDE_FRAC: f64 = 0.6;
/// Lowest height of the seal's centre above the feet, in blocks.
const SEAL_SPAWN_LOW: f64 = 1.05;
/// Highest height of the seal's centre above the feet, in blocks.
const SEAL_SPAWN_HIGH: f64 = 2.3;
/// Random tilt of the seal plane around the vertical axis, in radians.
const SEAL_SPAWN_YAW: f64 = 0.5;
/// Ticks the portal takes to open at the spawn spot.
const PORTAL_OPEN_TICKS: i64 = 4;
/// How fast the portal spins, radians per tick.
const SEAL_SPIN: f64 = 0.035;
/// Ticks the portal takes to close (shrink, fade, chain retract) at the end.
const CLOSE_TICKS: i64 = 8;

struct Pull {
    owner_entity: EntityRef,
    target: EntityRef,
    ticks_left: i32,
}

/// The client's copy of one chain effect, started by its own right-click.
struct ClientFx {
    target: EntityRef,
    start_time: Option<i64>,
    portal_center: Option<[f64; 3]>,
    portal_u: Option<[f64; 3]>,
    close_time: Option<i64>,
    last_target: Option<[f64; 3]>,
    phase: f64,
    seed: u64,
    nonce: u64,
}

struct State {
    pulls: Vec<Pull>,
    fx: Vec<ClientFx>,
    casts: u64,
}

const fn new_state() -> State {
    State {
        pulls: Vec::new(),
        fx: Vec::new(),
        casts: 0,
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

// --- deterministic per-cast randomness (no rng in the vocab) ---

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn frac(x: u64) -> f64 {
    (x >> 11) as f64 / (1u64 << 53) as f64
}

// --- geometry helpers ---

fn with_alpha(color: u32, alpha: f64) -> u32 {
    let a = ((((color >> 24) & 0xFF) as f64) * alpha.clamp(0.0, 1.0)).round() as u32;
    (a.min(255) << 24) | (color & 0x00FF_FFFF)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len < 1e-9 {
        [0.0, 1.0, 0.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

fn plane_point(center: [f64; 3], u: [f64; 3], v: [f64; 3], r: f64, a: f64) -> [f64; 3] {
    let (s, c) = a.sin_cos();
    [
        center[0] + (u[0] * c + v[0] * s) * r,
        center[1] + (u[1] * c + v[1] * s) * r,
        center[2] + (u[2] * c + v[2] * s) * r,
    ]
}

fn push_ring(
    lines: &mut Vec<WorldLine>,
    center: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    radius: f64,
    segs: usize,
    color: u32,
    width: f32,
) {
    let mut prev = plane_point(center, u, v, radius, 0.0);
    for i in 1..=segs {
        let p = plane_point(center, u, v, radius, TAU * i as f64 / segs as f64);
        lines.push(WorldLine::new(prev, p, color, width, WorldDepth::Tested));
        prev = p;
    }
}

/// A tiny white rune zigzag at radius `r` and angle `a` in the seal plane.
fn push_rune(
    lines: &mut Vec<WorldLine>,
    center: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    r: f64,
    a: f64,
    color: u32,
    width: f32,
) {
    let p0 = plane_point(center, u, v, r, a);
    let p1 = plane_point(center, u, v, r * 1.05, a + 0.045);
    let p2 = plane_point(center, u, v, r, a + 0.09);
    let p3 = plane_point(center, u, v, r * 1.05, a + 0.135);
    lines.push(WorldLine::new(p0, p1, color, width, WorldDepth::Tested));
    lines.push(WorldLine::new(p1, p2, color, width, WorldDepth::Tested));
    lines.push(WorldLine::new(p2, p3, color, width, WorldDepth::Tested));
}

/// A flat quad centred on `center`, spanning `half` along `u` and `v`.
fn push_plane_quad(
    quads: &mut Vec<WorldQuad>,
    center: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    half: f64,
    color: u32,
) {
    let p = |su: f64, sv: f64| -> [f64; 3] {
        [
            center[0] + (u[0] * su + v[0] * sv) * half,
            center[1] + (u[1] * su + v[1] * sv) * half,
            center[2] + (u[2] * su + v[2] * sv) * half,
        ]
    };
    quads.push(WorldQuad::new(
        [p(-1.0, 1.0), p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0)],
        color,
        WorldDepth::Tested,
    ));
}

/// The purple seal from the reference art: a jagged cracked outer band with
/// outward wisps and a soft haze, concentric purple rings, a ring of small
/// white runes, a rosette of eight branching white glyphs, and a white orb with
/// a lavender bloom. `u` and `v` span the plane. `time` drives the live haze,
/// wisp flicker and orb bloom pulse.
fn push_seal(
    lines: &mut Vec<WorldLine>,
    quads: &mut Vec<WorldQuad>,
    center: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    radius: f64,
    rot: f64,
    alpha: f64,
    time: f64,
) {
    // Jagged, cracked outer band of purple/white fragments.
    let shards = 36usize;
    let breathe = 1.0 + 0.018 * (time * 0.27).sin();
    let mut prev = [0.0f64; 3];
    for k in 0..=shards {
        let ang = rot + TAU * k as f64 / shards as f64;
        let h = frac(mix((k as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x51A7));
        let r = radius * (1.04 + 0.15 * h) * breathe;
        let p = plane_point(center, u, v, r, ang);
        if k > 0 {
            let color = if k % 3 == 0 {
                with_alpha(COLOR_GLYPH, alpha * 0.9)
            } else {
                with_alpha(COLOR_SEAL, alpha)
            };
            lines.push(WorldLine::new(prev, p, color, 2.4, WorldDepth::Tested));
        }
        if k < shards && k % 4 == 1 {
            // Crack running inward from the band.
            let inner = plane_point(center, u, v, radius * (0.82 + 0.05 * h), ang + 0.06);
            lines.push(WorldLine::new(
                p,
                inner,
                with_alpha(COLOR_SEAL, alpha * 0.55),
                1.4,
                WorldDepth::Tested,
            ));
        }
        prev = p;
    }
    // Wisps of violet energy flaring outward from the band, flickering.
    for k in 0..10 {
        let ang = rot + TAU * (k as f64 + 0.5) / 10.0;
        let h = frac(mix((k as u64 + 7).wrapping_mul(0x2545_F491_4F6C_DD1D) ^ 0x77));
        let flick = (time * 0.42 + k as f64 * 1.7).sin();
        let p0 = plane_point(center, u, v, radius * 1.19, ang);
        let p1 = plane_point(
            center,
            u,
            v,
            radius * (1.28 + 0.14 * h + 0.06 * flick),
            ang + 0.10 * (h - 0.5),
        );
        lines.push(WorldLine::new(
            p0,
            p1,
            with_alpha(COLOR_SEAL_DIM, alpha * (0.55 + 0.20 * flick)),
            1.6,
            WorldDepth::Tested,
        ));
    }
    // Soft smoky haze around the band: wide low-alpha rings stand in for the glow
    // bloom. They pulse in radius and opacity so the haze reads as alive.
    let h1 = 0.20 + 0.07 * (time * 0.33).sin();
    let h2 = 0.10 + 0.05 * (time * 0.27 + 0.8).sin();
    push_ring(
        lines,
        center,
        u,
        v,
        radius * (1.30 + 0.05 * (time * 0.21).sin()),
        30,
        with_alpha(COLOR_SEAL_DIM, alpha * h1),
        6.0,
    );
    push_ring(
        lines,
        center,
        u,
        v,
        radius * (1.46 + 0.08 * (time * 0.17 + 0.5).sin()),
        30,
        with_alpha(COLOR_SEAL_DIM, alpha * h2),
        9.0,
    );
    // Concentric bands.
    push_ring(lines, center, u, v, radius * 0.98, 30, with_alpha(COLOR_SEAL, alpha), 3.0);
    push_ring(lines, center, u, v, radius * 0.80, 28, with_alpha(COLOR_SEAL_DIM, alpha), 2.0);
    push_ring(lines, center, u, v, radius * 0.32, 22, with_alpha(COLOR_SEAL, alpha), 2.5);
    // Ring of small white runes between the two outer bands.
    for k in 0..24 {
        let ang = rot + TAU * k as f64 / 24.0;
        push_rune(
            lines,
            center,
            u,
            v,
            radius * 0.865,
            ang,
            with_alpha(COLOR_GLYPH, alpha * 0.85),
            1.4,
        );
    }
    // Rosette: eight radial spines with two pairs of branches each.
    let glyphs = 8usize;
    for k in 0..glyphs {
        let base = rot + TAU * k as f64 / glyphs as f64;
        let p0 = plane_point(center, u, v, radius * 0.34, base);
        let p1 = plane_point(center, u, v, radius * 0.76, base);
        lines.push(WorldLine::new(p0, p1, with_alpha(COLOR_GLYPH, alpha), 2.0, WorldDepth::Tested));
        for &(rr, off) in &[(0.48_f64, 0.20_f64), (0.62, 0.17)] {
            let q0 = plane_point(center, u, v, radius * rr, base);
            let q1 = plane_point(center, u, v, radius * (rr + 0.13), base + off);
            let q2 = plane_point(center, u, v, radius * (rr + 0.13), base - off);
            lines.push(WorldLine::new(q0, q1, with_alpha(COLOR_GLYPH, alpha), 1.8, WorldDepth::Tested));
            lines.push(WorldLine::new(q0, q2, with_alpha(COLOR_GLYPH, alpha), 1.8, WorldDepth::Tested));
        }
    }
    // White orb: a lavender bloom quad, a solid white core quad, a tight white ring and a halo.
    push_plane_quad(
        quads,
        center,
        u,
        v,
        radius * (0.26 + 0.02 * (time * 0.5).sin()),
        with_alpha(COLOR_SEAL, alpha * 0.22),
    );
    push_plane_quad(quads, center, u, v, radius * 0.11, with_alpha(COLOR_ORB, alpha));
    push_ring(lines, center, u, v, radius * 0.14, 14, with_alpha(COLOR_ORB, alpha), 3.2);
    push_ring(lines, center, u, v, radius * 0.22, 18, with_alpha(COLOR_SEAL, alpha * 0.5), 4.5);
}

/// Control-point offset for a curving chain between `from` and `to`: the chain
/// bulges by half of this at its middle. `amp` scales the curve (0 = straight).
fn chain_bend(from: [f64; 3], to: [f64; 3], amp: f64) -> [f64; 3] {
    if amp <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if dist < 0.05 {
        return [0.0, 0.0, 0.0];
    }
    let dir = [d[0] / dist, d[1] / dist, d[2] / dist];
    let s = cross(dir, [0.0, 1.0, 0.0]);
    let sl = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    let side = if sl < 1e-4 {
        [1.0, 0.0, 0.0]
    } else {
        [s[0] / sl, s[1] / sl, s[2] / sl]
    };
    let lateral = 2.0 * CHAIN_CURVE_LATERAL * dist * amp;
    let droop = 2.0 * CHAIN_CURVE_DROOP * dist * amp;
    [side[0] * lateral, -droop, side[2] * lateral]
}

/// A chain drawn as interlocking elliptical links along a quadratic curve.
/// `bend` is the control-point offset from the straight midpoint. `reach` draws
/// only the first `reach` of the curve (0..=1).
fn push_chain_curve(
    lines: &mut Vec<WorldLine>,
    from: [f64; 3],
    to: [f64; 3],
    bend: [f64; 3],
    reach: f64,
    color: u32,
    width: f32,
) {
    let reach = reach.clamp(0.0, 1.0);
    if reach <= 0.01 {
        return;
    }
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if dist < 0.05 {
        return;
    }
    let ctrl = [
        (from[0] + to[0]) * 0.5 + bend[0],
        (from[1] + to[1]) * 0.5 + bend[1],
        (from[2] + to[2]) * 0.5 + bend[2],
    ];
    let samples = 18usize;
    let mut pts: Vec<[f64; 3]> = Vec::with_capacity(samples + 1);
    let mut cum: Vec<f64> = Vec::with_capacity(samples + 1);
    let mut total = 0.0;
    for i in 0..=samples {
        let s = reach * i as f64 / samples as f64;
        let u = 1.0 - s;
        let p = [
            u * u * from[0] + 2.0 * u * s * ctrl[0] + s * s * to[0],
            u * u * from[1] + 2.0 * u * s * ctrl[1] + s * s * to[1],
            u * u * from[2] + 2.0 * u * s * ctrl[2] + s * s * to[2],
        ];
        if i > 0 {
            let q = pts[i - 1];
            total += ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
        }
        pts.push(p);
        cum.push(total);
    }
    if total < 0.05 {
        return;
    }
    let links = ((total / 0.26).ceil() as usize).clamp(1, 36);
    let step = total / links as f64;
    let half_len = step * 0.72;
    let half_wid = (step * 0.36).min(0.13);
    let segs = 8usize;
    let mut si = 0usize;
    for i in 0..links {
        let target = total * (i as f64 + 0.5) / links as f64;
        while si + 1 < samples && cum[si + 1] < target {
            si += 1;
        }
        let p0 = pts[si];
        let p1 = pts[si + 1];
        let seg = (cum[si + 1] - cum[si]).max(1e-6);
        let f = ((target - cum[si]) / seg).clamp(0.0, 1.0);
        let center = [
            p0[0] + (p1[0] - p0[0]) * f,
            p0[1] + (p1[1] - p0[1]) * f,
            p0[2] + (p1[2] - p0[2]) * f,
        ];
        let dir = normalize([p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]]);
        let helper = if dir[1].abs() > 0.92 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let side = normalize(cross(dir, helper));
        let up = normalize(cross(side, dir));
        let perp = if i % 2 == 0 { side } else { up };
        let mut prev = [
            center[0] + dir[0] * half_len,
            center[1] + dir[1] * half_len,
            center[2] + dir[2] * half_len,
        ];
        for k in 1..=segs {
            let (s, c) = (TAU * k as f64 / segs as f64).sin_cos();
            let p = [
                center[0] + dir[0] * half_len * c + perp[0] * half_wid * s,
                center[1] + dir[1] * half_len * c + perp[1] * half_wid * s,
                center[2] + dir[2] * half_len * c + perp[2] * half_wid * s,
            ];
            lines.push(WorldLine::new(prev, p, color, width, WorldDepth::Tested));
            prev = p;
        }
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
    /// Every cast is its own pull, so recasting stacks another chain.
    fn right_click_item(&self, host: HostSide<'_>, event: &mut RightClickItemEvent<'_>) -> Flow {
        match host {
            HostSide::Server(server) => {
                let host: &dyn Host = &*server;
                if event.click.stack.item().id(host) != Some(ITEM_ID) {
                    return Flow::Continue;
                }
                let owner = event.click.player;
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
                lock().pulls.push(Pull {
                    owner_entity: me,
                    target,
                    ticks_left: CHAIN_HOLD_TICKS,
                });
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
                let mut state = lock();
                state.casts = state.casts.wrapping_add(1);
                let nonce = state.casts;
                state.fx.push(ClientFx {
                    target,
                    start_time: None,
                    portal_center: None,
                    portal_u: None,
                    close_time: None,
                    last_target: None,
                    phase: 0.0,
                    seed: 0,
                    nonce,
                });
                Flow::Continue
            }
        }
    }

    /// Each server level tick: pull every held mob toward its caster.
    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let _ = event;
        let HostSide::Server(server) = host else {
            return;
        };
        let mut state = lock();
        let mut pulls = std::mem::take(&mut state.pulls);
        let mut i = 0usize;
        while i < pulls.len() {
            pulls[i].ticks_left -= 1;
            let ticks_left = pulls[i].ticks_left;
            let target = pulls[i].target;
            let owner_entity = pulls[i].owner_entity;
            let mut keep = ticks_left > 0;
            let mut pos_eye: Option<([f64; 3], [f64; 3])> = None;
            if keep {
                let host: &dyn Host = &*server;
                if target.is_alive(host) == Some(true) {
                    match (target.position(host), owner_entity.eye_position(host)) {
                        (Some(pos), Some(eye)) => pos_eye = Some((pos, eye)),
                        _ => keep = false,
                    }
                } else {
                    keep = false;
                }
            }
            if keep {
                if let Some((pos, eye)) = pos_eye {
                    let dx = eye[0] - pos[0];
                    let dy = eye[1] - pos[1];
                    let dz = eye[2] - pos[2];
                    let dist = (dx * dx + dy * dy + dz * dz).sqrt();
                    if dist <= CHAIN_STOP_DISTANCE {
                        let level = {
                            let host: &dyn Host = &*server;
                            target.level(host)
                        };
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
                        keep = false;
                    } else if dist > CHAIN_RANGE * 2.0 || dist <= 0.0 {
                        keep = false;
                    } else {
                        let inv = 1.0 / dist;
                        let speed = (dist * 0.08).clamp(0.05, PULL_SPEED_MAX);
                        let velocity = [dx * inv * speed, dy * inv * speed, dz * inv * speed];
                        let _ = target.set_delta_movement(server, velocity);
                        let _ = target.sync_velocity(server);
                    }
                }
            }
            if keep {
                i += 1;
            } else {
                pulls.swap_remove(i);
            }
        }
        state.pulls = pulls;
    }

    /// Each client frame: draw every live seal portal and its chain links.
    fn submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
        let h: &dyn Host = host;
        let view = event.view;
        let game_time = view.game_time;
        let Some(owner) = host.camera_entity() else {
            return;
        };
        let (Some(eye), Some(feet), Some(rot)) =
            (owner.eye_position(h), owner.position(h), owner.rotation(h))
        else {
            return;
        };
        let look = look_vector(&rot);
        // Horizontal forward/backward and side from the player's rotation, for
        // the random spawn area behind the back.
        let hl = (look[0] * look[0] + look[2] * look[2]).sqrt();
        let (fwd_x, fwd_z) = if hl > 1e-4 {
            (look[0] / hl, look[2] / hl)
        } else {
            (0.0, 1.0)
        };
        let back_x = -fwd_x;
        let back_z = -fwd_z;
        let side_x = -fwd_z;
        let side_z = fwd_x;

        struct FxDraw {
            age: i64,
            phase: f64,
            close_age: Option<i64>,
            target_pos: Option<[f64; 3]>,
            portal_center: [f64; 3],
            portal_u: [f64; 3],
        }

        let mut draws: Vec<FxDraw> = Vec::new();
        {
            let mut state = lock();
            state.fx.retain_mut(|fx| {
                let start = *fx.start_time.get_or_insert(game_time);
                if fx.seed == 0 {
                    let seed = mix(
                        (start as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                            ^ eye[0].to_bits().rotate_left(17)
                            ^ eye[2].to_bits().rotate_left(41)
                            ^ fx.nonce.wrapping_mul(0xD6E8_FEB8_6659_FD93),
                    );
                    fx.seed = seed;
                    fx.phase = frac(mix(seed ^ 0x3333)) * TAU;
                    // The seal opens at a random x/y/z spot behind the player's
                    // back: random distance back, random sideways spread, random
                    // height, and a random tilt of its plane. It is fixed in the
                    // world and does not follow the player.
                    let r1 = frac(mix(seed ^ 0x1111));
                    let r2 = frac(mix(seed ^ 0x2222));
                    let r3 = frac(mix(seed ^ 0x4444));
                    let r4 = frac(mix(seed ^ 0x5555));
                    let back_dist =
                        SEAL_SPAWN_MIN_BACK + (SEAL_SPAWN_MAX_BACK - SEAL_SPAWN_MIN_BACK) * r1;
                    let side_off = (r2 * 2.0 - 1.0) * back_dist * SEAL_SPAWN_SIDE_FRAC;
                    let height = SEAL_SPAWN_LOW + (SEAL_SPAWN_HIGH - SEAL_SPAWN_LOW) * r3;
                    fx.portal_center = Some([
                        feet[0] + back_x * back_dist + side_x * side_off,
                        feet[1] + height,
                        feet[2] + back_z * back_dist + side_z * side_off,
                    ]);
                    let yaw = (r4 * 2.0 - 1.0) * SEAL_SPAWN_YAW;
                    let (sy, cy) = yaw.sin_cos();
                    fx.portal_u = Some([
                        side_x * cy + back_x * sy,
                        0.0,
                        side_z * cy + back_z * sy,
                    ]);
                }
                let age = game_time - start;
                let target_pos = fx.target.position(h);
                if let Some(tp) = target_pos {
                    fx.last_target = Some(tp);
                }
                if fx.close_time.is_none() {
                    let dead = fx.target.is_alive(h) != Some(true);
                    let close = match target_pos {
                        Some(tp) => {
                            let dx = tp[0] - eye[0];
                            let dy = tp[1] - eye[1];
                            let dz = tp[2] - eye[2];
                            (dx * dx + dy * dy + dz * dz).sqrt() <= CHAIN_STOP_DISTANCE
                        }
                        None => true,
                    };
                    if dead || close || age >= CHAIN_HOLD_TICKS as i64 - CLOSE_TICKS {
                        fx.close_time = Some(game_time);
                    }
                }
                let close_age = fx.close_time.map(|ct| game_time - ct);
                if close_age.map_or(false, |c| c >= CLOSE_TICKS) {
                    return false;
                }
                draws.push(FxDraw {
                    age,
                    phase: fx.phase,
                    close_age,
                    target_pos: fx.last_target,
                    portal_center: fx.portal_center.unwrap_or(eye),
                    portal_u: fx.portal_u.unwrap_or([side_x, 0.0, side_z]),
                });
                true
            });
        }
        if draws.is_empty() {
            return;
        }

        let mut lines: Vec<WorldLine> = Vec::with_capacity(640 * draws.len());
        let mut quads: Vec<WorldQuad> = Vec::with_capacity(32 * draws.len());
        let v_up = [0.0, 1.0, 0.0];

        for d in &draws {
            // 1. The seal portal at its own spawn spot. It grows in, its haze
            //    pulses while open, and when its chain ends it shrinks and fades.
            let open = ((d.age as f64 + 1.0) / PORTAL_OPEN_TICKS as f64).min(1.0);
            let (close_scale, close_alpha, retract) = match d.close_age {
                Some(c) => {
                    let t = (c as f64 / CLOSE_TICKS as f64).clamp(0.0, 1.0);
                    (1.0 - 0.85 * t, 1.0 - t, t)
                }
                None => (1.0, 1.0, 0.0),
            };
            let alpha = ((open * 2.0).min(1.0) * close_alpha).clamp(0.0, 1.0);
            let radius = BACK_SEAL_RADIUS * (0.30 + 0.70 * open) * close_scale;
            if alpha > 0.01 && radius > 0.05 {
                push_seal(
                    &mut lines,
                    &mut quads,
                    d.portal_center,
                    d.portal_u,
                    v_up,
                    radius,
                    d.phase + d.age as f64 * SEAL_SPIN + d.close_age.unwrap_or(0) as f64 * 0.12,
                    alpha,
                    game_time as f64,
                );
            }
            // 2. The chain from that portal to the mob's chest. It shoots out in
            //    a slight curve while it finds the target, straightens once
            //    attached, and on close retracts back into the portal.
            if let Some(tp) = d.target_pos {
                let chest = [tp[0], tp[1] + 1.0, tp[2]];
                if retract < 1.0 {
                    let chain_end = [
                        d.portal_center[0] + (chest[0] - d.portal_center[0]) * (1.0 - retract),
                        d.portal_center[1] + (chest[1] - d.portal_center[1]) * (1.0 - retract),
                        d.portal_center[2] + (chest[2] - d.portal_center[2]) * (1.0 - retract),
                    ];
                    if d.age < EXTEND_TICKS {
                        let t = (d.age as f64 / EXTEND_TICKS as f64).clamp(0.0, 1.0);
                        let bend = chain_bend(d.portal_center, chain_end, 1.0 - t * t);
                        push_chain_curve(
                            &mut lines,
                            d.portal_center,
                            chain_end,
                            bend,
                            t.max(0.10),
                            COLOR_CHAIN,
                            2.6,
                        );
                    } else {
                        push_chain_curve(
                            &mut lines,
                            d.portal_center,
                            chain_end,
                            [0.0, 0.0, 0.0],
                            1.0,
                            COLOR_CHAIN,
                            2.6,
                        );
                    }
                }
            }
        }

        if !lines.is_empty() {
            let _ = event.draw.lines(&lines);
        }
        if !quads.is_empty() {
            let _ = event.draw.quads(&quads);
        }
    }
}
