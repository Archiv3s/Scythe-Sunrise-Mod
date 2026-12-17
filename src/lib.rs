//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! Right-clicking with the Withering Scythe starts a chain pull: the nearest
//! living mob in a narrow cone ahead of the player is pulled toward the seal
//! portal that opened for it. Each cast opens a seal at a random spot within
//! 3.6 blocks of the player, the seal's plane turns on any axis to face the
//! target, and the pull lasts up to 40 ticks (2 seconds). At most three seals
//! can be live at once; the 12-second cooldown starts once the last seal of
//! the sequence closes.
//!
//! A recast before the first seal's 2 seconds run out is a hold combo: the mob
//! the first seal caught is locked where it stands, the extra seals open on a
//! ring around that locked mob instead of near the player, and the lock (the
//! mob pinned at its anchor) lasts as long as right-clicks keep repeating.
//!
//! Crouch + right-click with the scythe opens the skill wheel on the client:
//! five slices around an open book in the middle, with the hovered skill's
//! description on the side. The pointer is freed while the wheel is open;
//! left-click picks the slice under the cursor and closes the wheel,
//! right-click just closes it. While crouching, right-click does not cast.
//!
//! Effects are drawn by the client as engine world geometry (unlit lines and
//! quads submitted from `submit_custom_geometry`), not vanilla particles, so
//! a launcher's low-performance particle setting does not cull them:
//!
//! * each cast opens a purple magic seal (jagged cracked outer band with
//!   outward wisps and a smoky haze, rune ring, glowing rings, white
//!   branching glyphs, white orb with a lavender bloom) at a random x/y/z
//!   spot within 3.6 blocks of the player, and it stays where it spawned
//!   while its chain is live,
//! * the seal's plane is oriented on any axis so its face looks at the
//!   target, and re-aims every frame while the mob moves,
//! * the chain shoots out of that seal in a slight curve toward the mob,
//!   straightens when it attaches, and retracts back into the seal as the
//!   seal shrinks and fades once the chain ends.

use std::f32::consts::{FRAC_PI_2 as HALF_PI32, TAU as TAU32};
use std::f64::consts::TAU;
use std::ops::ControlFlow;
use std::sync::Mutex;

use mod_api::{
    ClientHost, CriticalHitEvent, EntityRef, Flow, Host, HostSide, Hooks, LevelTickPostEvent,
    MouseButtonPreEvent, RenderGuiPostEvent, RightClickItemEvent, SoundSource,
    SubmitCustomGeometryEvent, WorldDepth, WorldLine, WorldQuad,
};

const ITEM_ID: &str = "scythe:withering_scythe";
/// Reach of the chain, in blocks.
const CHAIN_RANGE: f64 = 16.0;
/// cos(30 degrees): half-angle of the forward cone the target must be in.
const CHAIN_CONE_DOT: f64 = 0.866_025_4;
/// How long the target is held, in ticks (2 seconds).
const CHAIN_HOLD_TICKS: i32 = 40;
/// The pull stops once the mob is this close to the seal's centre.
const CHAIN_STOP_DISTANCE: f64 = 1.5;
/// Fastest pull speed, blocks per tick.
const PULL_SPEED_MAX: f64 = 0.8;
/// Most seals that can be live at once.
const MAX_ACTIVE_PULLS: usize = 3;
/// Cooldown after a sequence ends, in ticks (12 seconds).
const COOLDOWN_TICKS: i64 = 240;
/// Ticks without a right-click before a hold lock lets go.
const LOCK_HOLD_GRACE_TICKS: i32 = 12;
/// Nearest distance a combo seal can open around the locked enemy, in blocks.
const LOCK_SEAL_RING_MIN: f64 = 1.1;
/// Farthest distance a combo seal can open around the locked enemy, in blocks.
const LOCK_SEAL_RING_MAX: f64 = 1.8;
/// How close a locked mob is pinned to its lock anchor, in blocks.
const LOCK_ANCHOR_STOP: f64 = 0.35;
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
/// Radius of the seal portal, in blocks.
const SEAL_RADIUS: f64 = 0.95;
/// Farthest distance from the player a seal can open, in blocks.
const SEAL_SPAWN_RADIUS: f64 = 3.6;
/// Nearest distance from the player a seal can open, in blocks.
const SEAL_SPAWN_MIN: f64 = 1.0;
/// Height above the feet the spawn ball is centred on, in blocks.
const SEAL_SPAWN_CENTER_Y: f64 = 1.2;
/// Lowest height of a seal's centre above the feet, in blocks.
const SEAL_SPAWN_FLOOR: f64 = 0.4;
/// Ticks the portal takes to open at the spawn spot.
const PORTAL_OPEN_TICKS: i64 = 4;
/// How fast the portal spins, radians per tick.
const SEAL_SPIN: f64 = 0.035;
/// Ticks the portal takes to close (shrink, fade, chain retract) at the end.
const CLOSE_TICKS: i64 = 8;

// --- skill wheel ---

/// Slots on the skill wheel.
const SKILL_COUNT: usize = 5;
/// Names shown on the wheel slices.
const SKILL_NAMES: [&str; SKILL_COUNT] = [
    "CHAIN",
    "DEATH SLASH",
    "DEATH ANGEL WINGS",
    "EMPTY",
    "SACRIFICIAL",
];
/// Lines shown in the side panel for the hovered skill.
const SKILL_DESCS: [&[&str]; SKILL_COUNT] = [
    &[
        "Chains the nearest mob in range.",
        "Recast within 2s to lock it in place",
        "and open more seals around it.",
    ],
    &["A black slash that leaves a", "dark trail as it moves."],
    &["Black wings unfold from your back.", "They flap while you fly."],
    &["Nothing here yet."],
    &[
        "Purple-black circle under your feet",
        "grows to 50 blocks. Three pillars,",
        "black sky, purple lightning.",
        "Chains take the souls of everything",
        "within 120 blocks. 20 min cooldown.",
    ],
];
const SLICE_COLORS: [u32; SKILL_COUNT] = [
    0xFF3A_2A5C,
    0xFF4A_1F66,
    0xFF24_1A3A,
    0xFF1C_1C24,
    0xFF5A_2A8C,
];
const SLICE_ACTIVE_COLORS: [u32; SKILL_COUNT] = [
    0xFF5A_44A0,
    0xFF6A_2F90,
    0xFF3A_2D5A,
    0xFF2C_2C38,
    0xFF7A_3AB8,
];
const SLICE_HOVER_COLORS: [u32; SKILL_COUNT] = [
    0xFF7A_5FE0,
    0xFF8A_4FD0,
    0xFF5A_4A8A,
    0xFF44_4458,
    0xFFA0_60F0,
];

struct Pull {
    owner_entity: EntityRef,
    target: EntityRef,
    ticks_left: i32,
    center: [f64; 3],
    locked: bool,
    /// Set when the pull is done pulling but its seal is still playing the
    /// 8-tick close animation: no more movement, just tick down and drop.
    closing: bool,
}

/// Server-side hold lock: the mob `target` is pinned at `anchor` while
/// right-clicks keep refreshing `hold_left`.
#[derive(Clone, Copy)]
struct Lock {
    owner: EntityRef,
    target: EntityRef,
    anchor: [f64; 3],
    hold_left: i32,
}

/// Client-side mirror of the hold lock. `until` is a `game_time` tick.
#[derive(Clone, Copy)]
struct ClientLock {
    target: EntityRef,
    until: i64,
    anchor: [f64; 3],
}

/// The client's copy of one chain effect, started by its own right-click.
struct ClientFx {
    target: EntityRef,
    start_time: Option<i64>,
    center: [f64; 3],
    close_time: Option<i64>,
    last_target: Option<[f64; 3]>,
    phase: f64,
}

struct State {
    pulls: Vec<Pull>,
    lock: Option<Lock>,
    fx: Vec<ClientFx>,
    client_lock: Option<ClientLock>,
    casts: u64,
    cooldown_ticks: i64,
    client_now: i64,
    client_cooldown_until: i64,
    /// Skill wheel (client): open flag, hovered slice, picked skill.
    wheel_open: bool,
    wheel_hover: usize,
    active_skill: usize,
    /// Last drawn wheel centre and radius in GUI pixels, for hit testing.
    wheel_center: [f32; 2],
    wheel_radius: f32,
}

const fn new_state() -> State {
    State {
        pulls: Vec::new(),
        lock: None,
        fx: Vec::new(),
        client_lock: None,
        casts: 0,
        cooldown_ticks: 0,
        client_now: 0,
        client_cooldown_until: -1_000_000,
        wheel_open: false,
        wheel_hover: 0,
        active_skill: 0,
        wheel_center: [0.0, 0.0],
        wheel_radius: 0.0,
    }
}

static STATE: Mutex<State> = Mutex::new(new_state());

fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Which wheel slice a GUI-space cursor point is over, if any. Slice 0 starts at
/// the top and the slices run clockwise. The middle (where the book is) is dead.
fn wheel_pick(center: [f32; 2], radius: f32, cursor: [f32; 2]) -> Option<usize> {
    let dx = cursor[0] - center[0];
    let dy = cursor[1] - center[1];
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < radius * 0.42 || dist > radius * 1.04 {
        return None;
    }
    let step = TAU32 / SKILL_COUNT as f32;
    let a = dy.atan2(dx);
    let mut rel = a + HALF_PI32;
    while rel < 0.0 {
        rel += TAU32;
    }
    while rel >= TAU32 {
        rel -= TAU32;
    }
    let idx = (rel / step) as usize;
    Some(idx.min(SKILL_COUNT - 1))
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

/// Position rounded to half-block units, so client and server derive the same
/// seed even when their copies of the player position differ by a hair.
fn quant(v: f64) -> u64 {
    ((v * 2.0).round() as i64) as u64
}

fn seed_for(nonce: u64, eye: [f64; 3], feet: [f64; 3]) -> u64 {
    mix(nonce.wrapping_mul(0xD6E8_FEB8_6659_FD93)
        ^ quant(eye[0]).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ quant(eye[1]).rotate_left(21)
        ^ quant(eye[2]).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ quant(feet[0]).rotate_left(11)
        ^ quant(feet[2]).rotate_left(37))
}

/// Random seal centre anywhere within `SEAL_SPAWN_RADIUS` blocks of the player:
/// a uniform direction in a ball of radius 1.0 to 3.6 centred on the chest.
/// Fixed at cast time; both sides call this with the same seed.
fn spawn_center(seed: u64, feet: [f64; 3]) -> [f64; 3] {
    let r1 = frac(mix(seed ^ 0x1111));
    let r2 = frac(mix(seed ^ 0x2222));
    let r3 = frac(mix(seed ^ 0x4444));
    let z = r1 * 2.0 - 1.0;
    let a = r2 * TAU;
    let horiz = (1.0 - z * z).max(0.0).sqrt();
    let dir = [horiz * a.cos(), z, horiz * a.sin()];
    let r = SEAL_SPAWN_MIN + (SEAL_SPAWN_RADIUS - SEAL_SPAWN_MIN) * r3.cbrt();
    let cx = feet[0] + dir[0] * r;
    let cy = (feet[1] + SEAL_SPAWN_CENTER_Y + dir[1] * r).max(feet[1] + SEAL_SPAWN_FLOOR);
    let cz = feet[2] + dir[2] * r;
    [cx, cy, cz]
}

/// Where a combo seal opens around the locked enemy: a random spot on a ring
/// `LOCK_SEAL_RING_MIN..LOCK_SEAL_RING_MAX` blocks around the mob's chest, at a
/// slightly random height. `target_feet` is the mob's feet position.
fn combo_center(seed: u64, target_feet: [f64; 3]) -> [f64; 3] {
    let a = frac(mix(seed ^ 0x5555)) * TAU;
    let r = LOCK_SEAL_RING_MIN + (LOCK_SEAL_RING_MAX - LOCK_SEAL_RING_MIN) * frac(mix(seed ^ 0x6666));
    let y = (frac(mix(seed ^ 0x7777)) - 0.5) * 0.8;
    [
        target_feet[0] + a.cos() * r,
        target_feet[1] + 1.0 + y,
        target_feet[2] + a.sin() * r,
    ]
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
    /// A recast before the first seal's 2 seconds run out locks the mob and opens
    /// another seal around it. At most three seals live at once; the 12 s cooldown
    /// starts once the last seal of the sequence closes. Crouch + right-click opens
    /// the skill wheel on the client and does not cast.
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
                if me.is_shift_key_down(host) == Some(true) {
                    // Crouch + right-click opens the client's skill wheel.
                    return Flow::Continue;
                }
                let (Some(eye), Some(rot)) = (me.eye_position(host), me.rotation(host)) else {
                    return Flow::Continue;
                };
                let look = look_vector(&rot);
                let Some(feet) = me.position(host) else {
                    return Flow::Continue;
                };

                let mut sound_at: Option<[f64; 3]> = None;
                let mut state = lock();

                // 1. Hold: the target is already locked. Refresh the hold and, if
                //    the seal limit has not been reached, open another seal around it.
                if let Some(lk) = state.lock {
                    if lk.target.is_alive(host) != Some(true) {
                        state.lock = None;
                    } else if lk.owner == me {
                        if let Some(l) = state.lock.as_mut() {
                            l.hold_left = LOCK_HOLD_GRACE_TICKS;
                        }
                        if state.pulls.len() < MAX_ACTIVE_PULLS {
                            state.casts = state.casts.wrapping_add(1);
                            let seed = seed_for(state.casts, eye, feet);
                            let tpos = lk.target.position(host).unwrap_or(lk.anchor);
                            let center = combo_center(seed, tpos);
                            state.pulls.push(Pull {
                                owner_entity: me,
                                target: lk.target,
                                ticks_left: 0,
                                center,
                                locked: true,
                                closing: false,
                            });
                            sound_at = Some(tpos);
                        }
                        drop(state);
                        if let (Some(level), Some(pos)) = (me.level(host), sound_at) {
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
                        return Flow::Continue;
                    }
                }

                // 2. Recast before the first seal's 2 seconds run out: lock the mob
                //    where it stands and open a seal on a ring around it.
                let live: Option<(EntityRef, [f64; 3])> = state
                    .pulls
                    .iter()
                    .find(|p| {
                        p.owner_entity == me
                            && !p.locked
                            && !p.closing
                            && p.ticks_left > CLOSE_TICKS as i32
                            && p.target.is_alive(host) == Some(true)
                    })
                    .map(|p| (p.target, p.center));
                if let Some((target, first_center)) = live {
                    let anchor = target.position(host).unwrap_or(first_center);
                    state.lock = Some(Lock {
                        owner: me,
                        target,
                        anchor,
                        hold_left: LOCK_HOLD_GRACE_TICKS,
                    });
                    for p in state.pulls.iter_mut() {
                        if p.owner_entity == me && p.target == target {
                            p.locked = true;
                        }
                    }
                    if state.pulls.len() < MAX_ACTIVE_PULLS {
                        state.casts = state.casts.wrapping_add(1);
                        let seed = seed_for(state.casts, eye, feet);
                        let center = combo_center(seed, anchor);
                        state.pulls.push(Pull {
                            owner_entity: me,
                            target,
                            ticks_left: 0,
                            center,
                            locked: true,
                            closing: false,
                        });
                        sound_at = Some(anchor);
                    }
                    drop(state);
                    if let (Some(level), Some(pos)) = (me.level(host), sound_at) {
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
                    return Flow::Continue;
                }

                // 3. Normal single cast: cooldown and limit apply.
                if state.cooldown_ticks > 0 || state.pulls.len() >= MAX_ACTIVE_PULLS {
                    return Flow::Continue;
                }
                let Some(target) = server_chain_target(host, me, eye, look) else {
                    return Flow::Continue;
                };
                sound_at = target.position(host);
                state.casts = state.casts.wrapping_add(1);
                let seed = seed_for(state.casts, eye, feet);
                let center = spawn_center(seed, feet);
                state.pulls.push(Pull {
                    owner_entity: me,
                    target,
                    ticks_left: CHAIN_HOLD_TICKS,
                    center,
                    locked: false,
                    closing: false,
                });
                drop(state);
                if let (Some(level), Some(pos)) = (me.level(host), sound_at) {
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
                // Crouch + right-click: toggle the skill wheel and free the pointer
                // while it is open. No chain is cast.
                if me.is_shift_key_down(host) == Some(true) {
                    let now_open = {
                        let mut state = lock();
                        state.wheel_open = !state.wheel_open;
                        state.wheel_hover = state.active_skill;
                        state.wheel_open
                    };
                    client.set_mouse_grabbed(!now_open);
                    return Flow::Continue;
                }
                // Any other right-click while the wheel is open just closes it.
                {
                    let mut state = lock();
                    if state.wheel_open {
                        state.wheel_open = false;
                        drop(state);
                        client.set_mouse_grabbed(true);
                        return Flow::Continue;
                    }
                }
                let (Some(eye), Some(rot)) = (me.eye_position(host), me.rotation(host)) else {
                    return Flow::Continue;
                };
                let look = look_vector(&rot);
                let Some(feet) = me.position(host) else {
                    return Flow::Continue;
                };
                let mut state = lock();
                let now = state.client_now;

                // 1. Hold: refresh the lock and open another seal around the enemy.
                if let Some(lk) = state.client_lock {
                    if now > lk.until || lk.target.is_alive(host) != Some(true) {
                        state.client_lock = None;
                    } else {
                        if let Some(l) = state.client_lock.as_mut() {
                            l.until = now + LOCK_HOLD_GRACE_TICKS as i64;
                        }
                        if state.fx.len() < MAX_ACTIVE_PULLS {
                            state.casts = state.casts.wrapping_add(1);
                            let seed = seed_for(state.casts, eye, feet);
                            let tpos = lk.target.position(host).unwrap_or(lk.anchor);
                            let center = combo_center(seed, tpos);
                            let phase = frac(mix(seed ^ 0x3333)) * TAU;
                            state.fx.push(ClientFx {
                                target: lk.target,
                                start_time: None,
                                center,
                                close_time: None,
                                last_target: None,
                                phase,
                            });
                        }
                        return Flow::Continue;
                    }
                }

                // 2. Recast before the first seal's 2 seconds run out: lock the
                //    target and open a seal on a ring around it.
                let live: Option<(EntityRef, [f64; 3])> = state
                    .fx
                    .iter()
                    .find(|fx| fx.close_time.is_none() && fx.target.is_alive(host) == Some(true))
                    .map(|fx| (fx.target, fx.center));
                if let Some((target, first_center)) = live {
                    let anchor = target.position(host).unwrap_or(first_center);
                    state.client_lock = Some(ClientLock {
                        target,
                        until: now + LOCK_HOLD_GRACE_TICKS as i64,
                        anchor,
                    });
                    if state.fx.len() < MAX_ACTIVE_PULLS {
                        state.casts = state.casts.wrapping_add(1);
                        let seed = seed_for(state.casts, eye, feet);
                        let center = combo_center(seed, anchor);
                        let phase = frac(mix(seed ^ 0x3333)) * TAU;
                        state.fx.push(ClientFx {
                            target,
                            start_time: None,
                            center,
                            close_time: None,
                            last_target: None,
                            phase,
                        });
                    }
                    return Flow::Continue;
                }

                // 3. Normal single cast: cooldown and limit apply.
                if state.fx.len() >= MAX_ACTIVE_PULLS || now < state.client_cooldown_until {
                    return Flow::Continue;
                }
                let Some(target) = client_chain_target(host, me, eye, look) else {
                    return Flow::Continue;
                };
                state.casts = state.casts.wrapping_add(1);
                let seed = seed_for(state.casts, eye, feet);
                let center = spawn_center(seed, feet);
                let phase = frac(mix(seed ^ 0x3333)) * TAU;
                state.fx.push(ClientFx {
                    target,
                    start_time: None,
                    center,
                    close_time: None,
                    last_target: None,
                    phase,
                });
                Flow::Continue
            }
        }
    }

    /// While the skill wheel is open the pointer is free: left-click picks the
    /// slice under the cursor, right-click closes the wheel. Either way the
    /// mouse is grabbed again and the click is not passed on.
    fn mouse_button_pre(&self, host: &mut dyn ClientHost, event: &mut MouseButtonPreEvent) -> Flow {
        let (open, center, radius) = {
            let state = lock();
            (state.wheel_open, state.wheel_center, state.wheel_radius)
        };
        if !open {
            return Flow::Continue;
        }
        if event.pressed {
            if event.button == 0 {
                if let Some(idx) = wheel_pick(center, radius, host.cursor()) {
                    let mut state = lock();
                    state.active_skill = idx;
                    state.wheel_open = false;
                } else {
                    lock().wheel_open = false;
                }
            } else if event.button == 1 {
                lock().wheel_open = false;
            }
            host.set_mouse_grabbed(true);
        }
        Flow::Cancel
    }

    /// Draw the skill wheel over the HUD while it is open: five slices around
    /// an open book in the middle, and the hovered skill's description on the side.
    fn render_gui_post(&self, host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>) {
        let (open, active) = {
            let state = lock();
            (state.wheel_open, state.active_skill)
        };
        if !open {
            return;
        }
        let draw = &mut *event.draw;
        let [w, h] = draw.size();
        let cx = w * 0.5;
        let cy = h * 0.5;
        let r = (w.min(h) * 0.34).clamp(70.0, 150.0);
        let center = [cx, cy];
        let hover = wheel_pick(center, r, host.cursor()).unwrap_or(active.min(SKILL_COUNT - 1));
        {
            let mut state = lock();
            state.wheel_center = center;
            state.wheel_radius = r;
            state.wheel_hover = hover;
        }
        let inner = r * 0.46;
        let step = TAU32 / SKILL_COUNT as f32;
        for i in 0..SKILL_COUNT {
            let a0 = -HALF_PI32 + i as f32 * step + 0.025;
            let a1 = -HALF_PI32 + (i + 1) as f32 * step - 0.025;
            let (s0, c0) = a0.sin_cos();
            let (s1, c1) = a1.sin_cos();
            let p = |rad: f32, s: f32, c: f32| [cx + c * rad, cy + s * rad];
            let pts = [
                p(inner, s0, c0),
                p(r, s0, c0),
                p(r, s1, c1),
                p(inner, s1, c1),
            ];
            let color = if i == hover {
                SLICE_HOVER_COLORS[i]
            } else if i == active {
                SLICE_ACTIVE_COLORS[i]
            } else {
                SLICE_COLORS[i]
            };
            draw.quad(pts, color);
            let mid = (a0 + a1) * 0.5;
            let (sm, cm) = mid.sin_cos();
            let lr = (inner + r) * 0.5;
            let label = SKILL_NAMES[i];
            let tw = draw.text_width(label) * 0.5;
            draw.text_scaled(
                label,
                [cx + cm * lr - tw * 0.5, cy + sm * lr - 4.0],
                0.5,
                0xFFF3_EAFF,
                true,
            );
        }
        // Dark plate and the open book in the middle of the wheel.
        draw.fill(
            [cx - inner, cy - inner, inner * 2.0, inner * 2.0],
            0xE014_0C22,
        );
        let bw = inner * 0.86;
        let bh = inner * 0.62;
        // Covers.
        draw.quad(
            [
                [cx - bw - 4.0, cy - bh - 3.0],
                [cx, cy - bh + 5.0],
                [cx, cy + bh + 7.0],
                [cx - bw - 4.0, cy + bh + 1.0],
            ],
            0xFF2B_1D45,
        );
        draw.quad(
            [
                [cx + bw + 4.0, cy - bh - 3.0],
                [cx, cy - bh + 5.0],
                [cx, cy + bh + 7.0],
                [cx + bw + 4.0, cy + bh + 1.0],
            ],
            0xFF2B_1D45,
        );
        // Open pages.
        draw.quad(
            [
                [cx - bw, cy - bh],
                [cx - 3.0, cy - bh + 8.0],
                [cx - 3.0, cy + bh + 4.0],
                [cx - bw, cy + bh - 2.0],
            ],
            0xFFF3_EAFF,
        );
        draw.quad(
            [
                [cx + bw, cy - bh],
                [cx + 3.0, cy - bh + 8.0],
                [cx + 3.0, cy + bh + 4.0],
                [cx + bw, cy + bh - 2.0],
            ],
            0xFFF3_EAFF,
        );
        // Spine.
        draw.fill(
            [cx - 2.0, cy - bh + 7.0, 4.0, bh * 2.0 - 3.0],
            0xFF7E_57C2,
        );
        // Decorative lines of text on the pages.
        for k in 0..4 {
            let y = cy - bh + 20.0 + k as f32 * 8.0;
            draw.fill([cx - bw + 8.0, y, bw - 16.0, 2.0], 0xFF6A_5A8E);
            draw.fill([cx + 8.0, y, bw - 16.0, 2.0], 0xFF6A_5A8E);
        }
        // Description panel for the hovered skill.
        let pw = 124.0;
        let ph = 84.0;
        let panel_right = cx + r + 12.0;
        let (px, py) = if panel_right + pw <= w - 6.0 {
            (panel_right, cy - ph * 0.5)
        } else {
            (8.0, (cy + r + 8.0).min(h - ph - 6.0))
        };
        draw.fill([px, py, pw, ph], 0xC8_100A1E);
        draw.fill([px, py, pw, 2.0], 0xFFB0_7CFF);
        draw.text(SKILL_NAMES[hover], [px + 6.0, py + 7.0], 0xFFB0_7CFF, false);
        let mut ty = py + 21.0;
        for line in SKILL_DESCS[hover] {
            draw.text(line, [px + 6.0, ty], 0xFFF3_EAFF, false);
            ty += 10.0;
        }
    }

    /// Each server level tick: tick the cooldown, tick the hold lock, and move
    /// every held mob (pinned to its lock anchor while locked, otherwise pulled
    /// toward the seal that caught it).
    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let _ = event;
        let HostSide::Server(server) = host else {
            return;
        };
        let mut state = lock();
        if state.cooldown_ticks > 0 {
            state.cooldown_ticks -= 1;
        }
        // Hold lock: let go once right-clicks stop arriving for the grace time,
        // or when the locked mob dies. The released seals close over CLOSE_TICKS.
        if let Some(lk) = state.lock {
            let alive = {
                let h: &dyn Host = &*server;
                lk.target.is_alive(h) == Some(true)
            };
            if !alive || lk.hold_left <= 1 {
                state.lock = None;
                for p in state.pulls.iter_mut() {
                    if p.locked {
                        p.locked = false;
                        p.closing = true;
                        p.ticks_left = CLOSE_TICKS as i32;
                    }
                }
            } else if let Some(l) = state.lock.as_mut() {
                l.hold_left -= 1;
            }
        }
        let lock_now = state.lock;
        let had_pulls = !state.pulls.is_empty();
        let mut pulls = std::mem::take(&mut state.pulls);
        let mut i = 0usize;
        while i < pulls.len() {
            let locked = pulls[i].locked;
            let closing = pulls[i].closing;
            if !locked {
                pulls[i].ticks_left -= 1;
            }
            let ticks_left = pulls[i].ticks_left;
            let target = pulls[i].target;
            let owner_entity = pulls[i].owner_entity;
            let center = pulls[i].center;
            let mut keep = locked || ticks_left > 0;
            let mut pos_cur: Option<[f64; 3]> = None;
            if keep && !closing {
                let h: &dyn Host = &*server;
                let ok = target.is_alive(h) == Some(true) && owner_entity.eye_position(h).is_some();
                let pos_opt = if ok { target.position(h) } else { None };
                match pos_opt {
                    Some(p) => pos_cur = Some(p),
                    None => {
                        if locked || ticks_left > 0 {
                            pulls[i].closing = true;
                            pulls[i].ticks_left = CLOSE_TICKS as i32;
                        } else {
                            keep = false;
                        }
                    }
                }
            }
            if keep && !closing {
                if let Some(pos) = pos_cur {
                    if locked {
                        // Hold: pin the mob at the lock anchor.
                        if let Some(lk) = lock_now {
                            let dx = lk.anchor[0] - pos[0];
                            let dy = lk.anchor[1] - pos[1];
                            let dz = lk.anchor[2] - pos[2];
                            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
                            let velocity = if dist <= LOCK_ANCHOR_STOP {
                                [0.0, 0.0, 0.0]
                            } else {
                                let inv = 1.0 / dist;
                                let speed = (dist * 0.25).clamp(0.05, PULL_SPEED_MAX);
                                [dx * inv * speed, dy * inv * speed, dz * inv * speed]
                            };
                            let _ = target.set_delta_movement(server, velocity);
                            let _ = target.sync_velocity(server);
                        }
                    } else {
                        let dx = center[0] - pos[0];
                        let dy = center[1] - pos[1];
                        let dz = center[2] - pos[2];
                        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
                        if dist <= CHAIN_STOP_DISTANCE {
                            let level = {
                                let h: &dyn Host = &*server;
                                target.level(h)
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
                            pulls[i].closing = true;
                            pulls[i].ticks_left = CLOSE_TICKS as i32;
                        } else if dist <= 0.0 || dist > CHAIN_RANGE * 2.0 + 8.0 {
                            pulls[i].closing = true;
                            pulls[i].ticks_left = CLOSE_TICKS as i32;
                        } else {
                            let inv = 1.0 / dist;
                            let speed = (dist * 0.08).clamp(0.05, PULL_SPEED_MAX);
                            let velocity = [dx * inv * speed, dy * inv * speed, dz * inv * speed];
                            let _ = target.set_delta_movement(server, velocity);
                            let _ = target.sync_velocity(server);
                        }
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
        // Cooldown starts once the last seal of the sequence has closed.
        if had_pulls && state.pulls.is_empty() && state.cooldown_ticks <= 0 {
            state.cooldown_ticks = COOLDOWN_TICKS;
        }
    }

    /// Each client frame: draw every live seal portal and its chain links.
    fn submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>) {
        let h: &dyn Host = host;
        let view = event.view;
        let game_time = view.game_time;
        {
            let mut state = lock();
            state.client_now = game_time;
        }
        let Some(owner) = host.camera_entity() else {
            return;
        };
        let Some(eye) = owner.eye_position(h) else {
            return;
        };

        struct FxDraw {
            age: i64,
            phase: f64,
            close_age: Option<i64>,
            target_pos: Option<[f64; 3]>,
            center: [f64; 3],
        }

        let mut draws: Vec<FxDraw> = Vec::new();
        {
            let mut state = lock();
            let had_fx = !state.fx.is_empty();
            // The hold lock let go (right-clicks stopped, or its target died):
            // force-close every seal of that target over CLOSE_TICKS.
            if let Some(lk) = state.client_lock {
                if game_time > lk.until || lk.target.is_alive(h) != Some(true) {
                    for fx in state.fx.iter_mut() {
                        if fx.target == lk.target && fx.close_time.is_none() {
                            fx.close_time = Some(game_time);
                        }
                    }
                    state.client_lock = None;
                }
            }
            let lock_until: Option<(EntityRef, i64)> = state.client_lock.map(|lk| (lk.target, lk.until));
            state.fx.retain_mut(|fx| {
                let start = *fx.start_time.get_or_insert(game_time);
                let age = game_time - start;
                let target_pos = fx.target.position(h);
                if let Some(tp) = target_pos {
                    fx.last_target = Some(tp);
                }
                if fx.close_time.is_none() {
                    let locked = lock_until
                        .map_or(false, |(t, until)| t == fx.target && game_time <= until);
                    if !locked {
                        let dead = fx.target.is_alive(h) != Some(true);
                        let close = match target_pos {
                            Some(tp) => {
                                let dx = tp[0] - fx.center[0];
                                let dy = tp[1] - fx.center[1];
                                let dz = tp[2] - fx.center[2];
                                (dx * dx + dy * dy + dz * dz).sqrt() <= CHAIN_STOP_DISTANCE
                            }
                            None => true,
                        };
                        if dead || close || age >= CHAIN_HOLD_TICKS as i64 - CLOSE_TICKS {
                            fx.close_time = Some(game_time);
                        }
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
                    center: fx.center,
                });
                true
            });
            // Cooldown starts once every seal of the sequence has finished closing.
            if had_fx && state.fx.is_empty() {
                state.client_cooldown_until = game_time + COOLDOWN_TICKS;
            }
            if let Some(lk) = state.client_lock {
                if game_time > lk.until {
                    state.client_lock = None;
                }
            }
        }
        if draws.is_empty() {
            return;
        }

        let mut lines: Vec<WorldLine> = Vec::with_capacity(640 * draws.len());
        let mut quads: Vec<WorldQuad> = Vec::with_capacity(32 * draws.len());

        for d in &draws {
            // 1. The seal portal at its own spawn spot. Its plane turns on any
            //    axis to face the target (re-aimed every frame), grows in, its
            //    haze pulses while open, and when its chain ends it shrinks and fades.
            let aim = match d.target_pos {
                Some(tp) => [tp[0], tp[1] + 1.0, tp[2]],
                None => eye,
            };
            let n = normalize([
                aim[0] - d.center[0],
                aim[1] - d.center[1],
                aim[2] - d.center[2],
            ]);
            let helper = if n[1].abs() > 0.92 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let u = normalize(cross(n, helper));
            let v = normalize(cross(n, u));

            let open = ((d.age as f64 + 1.0) / PORTAL_OPEN_TICKS as f64).min(1.0);
            let (close_scale, close_alpha, retract) = match d.close_age {
                Some(c) => {
                    let t = (c as f64 / CLOSE_TICKS as f64).clamp(0.0, 1.0);
                    (1.0 - 0.85 * t, 1.0 - t, t)
                }
                None => (1.0, 1.0, 0.0),
            };
            let alpha = ((open * 2.0).min(1.0) * close_alpha).clamp(0.0, 1.0);
            let radius = SEAL_RADIUS * (0.30 + 0.70 * open) * close_scale;
            if alpha > 0.01 && radius > 0.05 {
                push_seal(
                    &mut lines,
                    &mut quads,
                    d.center,
                    u,
                    v,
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
                        d.center[0] + (chest[0] - d.center[0]) * (1.0 - retract),
                        d.center[1] + (chest[1] - d.center[1]) * (1.0 - retract),
                        d.center[2] + (chest[2] - d.center[2]) * (1.0 - retract),
                    ];
                    if d.age < EXTEND_TICKS {
                        let t = (d.age as f64 / EXTEND_TICKS as f64).clamp(0.0, 1.0);
                        let bend = chain_bend(d.center, chain_end, 1.0 - t * t);
                        push_chain_curve(
                            &mut lines,
                            d.center,
                            chain_end,
                            bend,
                            t.max(0.10),
                            COLOR_CHAIN,
                            2.6,
                        );
                    } else {
                        push_chain_curve(
                            &mut lines,
                            d.center,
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
