//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! Right-clicking with the Withering Scythe starts a chain pull: the nearest
//! living mob in a narrow cone ahead of the player is pulled toward the
//! player's eyes for up to 40 ticks (2 seconds), stopping when it gets within
//! 1.5 blocks or dies. The chain has a 5 second cooldown and only starts when
//! it finds a target.
//!
//! Effects are drawn by the client as engine world geometry (unlit lines and
//! quads submitted from `submit_custom_geometry`), not vanilla particles, so
//! a launcher's low-performance particle setting does not cull them:
//!
//! * the purple magic seal (jagged cracked outer band with outward wisps and a
//!   smoky haze, rune ring, glowing rings, white branching glyphs, white orb
//!   with a lavender bloom) is summoned in place directly behind the player's
//!   back as one upright vertical circle, at the fixed spot where the player
//!   cast; it stays in its summon place and does not follow the player,
//! * red petal quads burst out of that circle and a white splash ring expands
//!   around it as it materializes, and its haze pulses while it is open,
//! * the chain shoots out of the circle toward the mob with a slight bow while
//!   it finds the target, straightens once it attaches, and retracts into the
//!   circle while the mob is pulled,
//! * a white slash crescent sweeps out ahead of the player as the chain fires,
//! * when the chain ends the circle shrinks and fades away.

use std::f64::consts::{PI, TAU};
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

/// 0xAARRGGBB colours.
const COLOR_CHAIN: u32 = 0xFF2A_2140;
const COLOR_SEAL: u32 = 0xFFB0_7CFF;
const COLOR_SEAL_DIM: u32 = 0xFF7E_57C2;
const COLOR_GLYPH: u32 = 0xFFF3_EAFF;
const COLOR_ORB: u32 = 0xFFFF_FFFF;
const COLOR_PETAL: u32 = 0xFFE2_3B57;
const COLOR_SPLASH: u32 = 0xFFFF_FFFF;

/// Ticks the seal takes to materialize before the chain fires.
const SUMMON_TICKS: i64 = 8;
/// Ticks the red petal burst lasts.
const PETAL_TICKS: i64 = 7;
/// Ticks the white splash ring lasts.
const SPLASH_TICKS: i64 = 9;
/// Radius of the summoned circle floating behind the player's back, in blocks.
const BACK_SEAL_RADIUS: f64 = 0.95;
/// Height above the feet where the circle's centre sits, in blocks.
const BACK_SEAL_LIFT: f64 = 1.15;
/// Distance behind the player where the circle sits, in blocks.
const BACK_SEAL_OFFSET: f64 = 0.40;
/// How fast the circle spins, radians per tick.
const SEAL_SPIN: f64 = 0.035;
/// Ticks the circle takes to close (shrink, fade, chain retract) at the end.
const CLOSE_TICKS: i64 = 8;
/// Ticks the chain takes to shoot out from the circle to the mob.
const CHAIN_EXTEND_TICKS: i64 = 5;
/// Most sideways bow of the chain while it is still flying toward the mob, in blocks.
const CHAIN_CURVE: f64 = 0.55;
/// Number of red petals in the cast burst.
const PETALS: usize = 14;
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

/// Where the circle was summoned: a fixed spot in the world directly behind
/// the player's back, with the two axes spanning its upright plane.
#[derive(Clone, Copy)]
struct PortalSpot {
    center: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
}

/// The client's copy of the chain effect, started by its own right-click.
struct ClientFx {
    target: EntityRef,
    start_time: Option<i64>,
    portal: Option<PortalSpot>,
    close_time: Option<i64>,
    last_target: Option<[f64; 3]>,
    phase: f64,
    seed: u64,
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

/// Red petal quads thrown out from the summoned circle centre when the cast fires.
fn push_petals(
    quads: &mut Vec<WorldQuad>,
    head: [f64; 3],
    left: [f64; 3],
    up: [f64; 3],
    age: i64,
    seed: u64,
) {
    let t = age as f64;
    let life = PETAL_TICKS as f64;
    let fade = (1.0 - t / life).clamp(0.0, 1.0);
    if fade <= 0.0 {
        return;
    }
    for k in 0..PETALS {
        let kseed = mix(seed ^ (k as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let yaw = frac(kseed) * TAU;
        let elev = frac(mix(kseed ^ 0xAA11)) * 0.85 + 0.05;
        let horiz = (1.0 - elev * elev).max(0.0).sqrt();
        let dir = [yaw.cos() * horiz, elev, yaw.sin() * horiz];
        let speed = 0.10 + frac(mix(kseed ^ 0xBB22)) * 0.22;
        let drift = 0.0035 * t * t;
        let p = [
            head[0] + dir[0] * speed * t,
            head[1] + dir[1] * speed * t - drift,
            head[2] + dir[2] * speed * t,
        ];
        let size = 0.085 * (1.0 - 0.45 * t / life);
        let spin = frac(mix(kseed ^ 0xCC33)) * TAU + t * 0.55;
        let (s, c) = spin.sin_cos();
        let e1 = [
            left[0] * c + up[0] * s,
            left[1] * c + up[1] * s,
            left[2] * c + up[2] * s,
        ];
        let e2 = [
            -left[0] * s + up[0] * c,
            -left[1] * s + up[1] * c,
            -left[2] * s + up[2] * c,
        ];
        let w = size * 0.55;
        let l = size * 1.45;
        let tl = [p[0] - e1[0] * w + e2[0] * l, p[1] - e1[1] * w + e2[1] * l, p[2] - e1[2] * w + e2[2] * l];
        let bl = [p[0] - e1[0] * w - e2[0] * l, p[1] - e1[1] * w - e2[1] * l, p[2] - e1[2] * w - e2[2] * l];
        let br = [p[0] + e1[0] * w - e2[0] * l, p[1] + e1[1] * w - e2[1] * l, p[2] + e1[2] * w - e2[2] * l];
        let tr = [p[0] + e1[0] * w + e2[0] * l, p[1] + e1[1] * w + e2[1] * l, p[2] + e1[2] * w + e2[2] * l];
        quads.push(WorldQuad::new(
            [tl, bl, br, tr],
            with_alpha(COLOR_PETAL, fade),
            WorldDepth::Tested,
        ));
    }
}

/// A chain drawn as interlocking elliptical links in alternating planes.
/// `sag` bows the chain sideways along a quadratic Bezier while it is still
/// flying toward the target; at 0 the chain is a straight line.
fn push_chain(
    lines: &mut Vec<WorldLine>,
    from: [f64; 3],
    to: [f64; 3],
    sag: f64,
    color: u32,
    width: f32,
) {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if dist < 0.05 {
        return;
    }
    let dir = [d[0] / dist, d[1] / dist, d[2] / dist];
    let helper = if dir[1].abs() > 0.92 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let side = normalize(cross(dir, helper));
    let mid = [
        (from[0] + to[0]) * 0.5,
        (from[1] + to[1]) * 0.5,
        (from[2] + to[2]) * 0.5,
    ];
    let ctrl = [
        mid[0] + side[0] * sag,
        mid[1] + side[1] * sag,
        mid[2] + side[2] * sag,
    ];
    let links = ((dist / 0.26).ceil() as usize).clamp(3, 36);
    let step = dist / links as f64;
    let half_len = step * 0.72;
    let half_wid = (step * 0.36).min(0.13);
    let segs = 8usize;
    for i in 0..links {
        let t = (i as f64 + 0.5) / links as f64;
        let w = 1.0 - t;
        let p = [
            w * w * from[0] + 2.0 * w * t * ctrl[0] + t * t * to[0],
            w * w * from[1] + 2.0 * w * t * ctrl[1] + t * t * to[1],
            w * w * from[2] + 2.0 * w * t * ctrl[2] + t * t * to[2],
        ];
        let tangent = normalize([
            2.0 * w * (ctrl[0] - from[0]) + 2.0 * t * (to[0] - ctrl[0]),
            2.0 * w * (ctrl[1] - from[1]) + 2.0 * t * (to[1] - ctrl[1]),
            2.0 * w * (ctrl[2] - from[2]) + 2.0 * t * (to[2] - ctrl[2]),
        ]);
        let helper2 = if tangent[1].abs() > 0.92 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let tside = normalize(cross(tangent, helper2));
        let tup = normalize(cross(tside, tangent));
        let perp = if i % 2 == 0 { tside } else { tup };
        let mut prev = [
            p[0] + tangent[0] * half_len,
            p[1] + tangent[1] * half_len,
            p[2] + tangent[2] * half_len,
        ];
        for k in 1..=segs {
            let (s, c) = (TAU * k as f64 / segs as f64).sin_cos();
            let q = [
                p[0] + tangent[0] * half_len * c + perp[0] * half_wid * s,
                p[1] + tangent[1] * half_len * c + perp[1] * half_wid * s,
                p[2] + tangent[2] * half_len * c + perp[2] * half_wid * s,
            ];
            lines.push(WorldLine::new(prev, q, color, width, WorldDepth::Tested));
            prev = q;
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
                    portal: None,
                    close_time: None,
                    last_target: None,
                    phase: 0.0,
                    seed: 0,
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

    /// Each client frame: draw the summoned circle behind the player's back,
    /// the petal burst, the splash ring, the chain and the slash crescent.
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
        let hl = (look[0] * look[0] + look[2] * look[2]).sqrt();
        let (fwd_x, fwd_z) = if hl > 1e-4 {
            (look[0] / hl, look[2] / hl)
        } else {
            (0.0, 1.0)
        };

        let (age, phase, seed, close_age, target_pos_opt, portal) = {
            let mut state = lock();
            let Some(fx) = state.fx.as_mut() else {
                return;
            };
            let start = *fx.start_time.get_or_insert(game_time);
            if fx.seed == 0 {
                let seed = mix(
                    (start as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
                        ^ eye[0].to_bits().rotate_left(17)
                        ^ eye[2].to_bits().rotate_left(41),
                );
                fx.seed = seed;
                fx.phase = frac(mix(seed ^ 0x3333)) * TAU;
            }
            // The summon spot is fixed once, directly behind the player's back
            // at the moment of the cast; afterwards it never follows the player.
            if fx.portal.is_none() {
                fx.portal = Some(PortalSpot {
                    center: [
                        feet[0] - fwd_x * BACK_SEAL_OFFSET,
                        feet[1] + BACK_SEAL_LIFT,
                        feet[2] - fwd_z * BACK_SEAL_OFFSET,
                    ],
                    u: [-fwd_z, 0.0, fwd_x],
                    v: [0.0, 1.0, 0.0],
                });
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
            let phase = fx.phase;
            let seed = fx.seed;
            let last = fx.last_target;
            let portal = fx.portal.unwrap();
            let close_age = fx.close_time.map(|ct| game_time - ct);
            if close_age.map_or(false, |c| c >= CLOSE_TICKS) {
                state.fx = None;
                return;
            }
            (age, phase, seed, close_age, last, portal)
        };

        let mut lines: Vec<WorldLine> = Vec::with_capacity(640);
        let mut quads: Vec<WorldQuad> = Vec::with_capacity(32);

        // 1. One upright vertical circle summoned in place directly behind the
        //    player's back. It grows and fades in at the cast spot, stays there
        //    while the chain is live, then shrinks and fades out at the end.
        let open = ((age + 1) as f64 / 4.0).min(1.0);
        let (close_scale, close_alpha, retract) = match close_age {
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
                portal.center,
                portal.u,
                portal.v,
                radius,
                phase + age as f64 * SEAL_SPIN + close_age.unwrap_or(0) as f64 * 0.12,
                alpha,
                game_time as f64,
            );
        }
        // 2. Red petal burst out of the summoned circle.
        if age <= PETAL_TICKS {
            let cl = view.camera_left();
            let cu = view.camera_up();
            let left = [cl[0] as f64, cl[1] as f64, cl[2] as f64];
            let up = [cu[0] as f64, cu[1] as f64, cu[2] as f64];
            push_petals(&mut quads, portal.center, left, up, age, seed);
        }
        // 3. White splash ring and spikes around the summoned circle.
        if age >= 1 && age <= SPLASH_TICKS {
            let t = (age - 1) as f64 / (SPLASH_TICKS - 1) as f64;
            let sa = (1.0 - t).clamp(0.0, 1.0);
            let r = 0.15 + 0.95 * t;
            push_ring(&mut lines, portal.center, portal.u, portal.v, r, 22, with_alpha(COLOR_SPLASH, sa), 2.5);
            for k in 0..10 {
                let ang = phase + TAU * k as f64 / 10.0;
                let p0 = plane_point(portal.center, portal.u, portal.v, r * 0.75, ang);
                let p1 = plane_point(portal.center, portal.u, portal.v, r * 1.3, ang);
                lines.push(WorldLine::new(p0, p1, with_alpha(COLOR_SPLASH, sa), 2.0, WorldDepth::Tested));
            }
        }
        // 4. Chain: shoots from the circle toward the mob with a slight bow while
        //    it finds the target, goes straight once attached, and retracts into
        //    the circle while the mob is pulled.
        if age >= SUMMON_TICKS {
            if let Some(tp) = target_pos_opt {
                let chest = [tp[0], tp[1] + 1.0, tp[2]];
                if retract < 1.0 {
                    let ext = ((age - SUMMON_TICKS) as f64 / CHAIN_EXTEND_TICKS as f64).clamp(0.0, 1.0);
                    let full = [
                        chest[0] - portal.center[0],
                        chest[1] - portal.center[1],
                        chest[2] - portal.center[2],
                    ];
                    let full_len = (full[0] * full[0] + full[1] * full[1] + full[2] * full[2]).sqrt();
                    let reach = (1.0 - retract) * ext;
                    let chain_end = [
                        portal.center[0] + full[0] * reach,
                        portal.center[1] + full[1] * reach,
                        portal.center[2] + full[2] * reach,
                    ];
                    let sag = (full_len * reach * 0.10).min(CHAIN_CURVE) * (1.0 - ext);
                    push_chain(&mut lines, portal.center, chain_end, sag, COLOR_CHAIN, 2.6);
                }
            }
        }
        // 5. White slash crescent sweeping out ahead of the player as the chain fires.
        if age >= SUMMON_TICKS {
            let slash_age = age - SUMMON_TICKS;
            if slash_age < SLASH_TICKS {
                let cf = view.camera_forward();
                let fwd = [cf[0] as f64, cf[1] as f64, cf[2] as f64];
                let fade = 1.0 - slash_age as f64 / SLASH_TICKS as f64;
                let alpha = (fade * 210.0).clamp(0.0, 255.0) as u32;
                let color = (alpha << 24) | SLASH_RGB;
                let hlen = (fwd[0] * fwd[0] + fwd[2] * fwd[2]).sqrt();
                if hlen > 1e-4 {
                    let sx = fwd[0] / hlen;
                    let sz = fwd[2] / hlen;
                    let (rx, rz) = (-sz, sx);
                    let base = [eye[0], eye[1] - 0.35, eye[2]];
                    let half = SLASH_HALF_ANGLE.to_radians();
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
                        let d0 = [sx * a0.cos() + rx * a0.sin(), sz * a0.cos() + rz * a0.sin()];
                        let d1 = [sx * a1.cos() + rx * a1.sin(), sz * a1.cos() + rz * a1.sin()];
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
