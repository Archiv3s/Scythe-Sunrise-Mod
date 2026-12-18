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
//! Crouch + right-click opens the skill wheel (a mod screen): five slices around
//! an open book in the middle, a description panel on the right. Clicking a
//! slice equips it and tells the server. The skills are CHAIN, DEATH SLASH,
//! DEATH ANGEL WINGS, ??? (empty) and SACRIFICIAL.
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

use std::f32::consts::TAU as TAU_F;
use std::f64::consts::TAU;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};

use mod_api::{
    ClientHost, ComputeFogColorEvent, CriticalHitEvent, DrawContext, EntityRef, Flow, GuiVertex,
    Host, HostSide, Hooks, IPayloadContext, IPayloadHandler, LevelTickPostEvent, PayloadBytes,
    PayloadHandleError, PayloadId, PlayerRef, Registrar, RegistrationContext, RenderFogEvent,
    RightClickItemEvent, ScreenMouseButtonPressedPreEvent, ScreenRenderPostEvent, ServerHost,
    SettingKey, SettingSpec, SoundSource, SubmitCustomGeometryEvent, WorldDepth, WorldLine, WorldQuad,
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
/// Setting keys for the editable cooldowns (Options > Mods, in seconds, for testing).
const SET_CHAIN_CD: &str = "chain_cooldown";
const SET_SLASH_CD: &str = "slash_cooldown";
const SET_WINGS_CD: &str = "wings_cooldown";
const SET_SAC_CD: &str = "sacrificial_cooldown";
const CATEGORY_COOLDOWNS: &str = "scythe.category.cooldowns";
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

// --- Skill wheel ---
/// Raw channel id the client uses to tell the server which wheel skill is selected.
const CHANNEL: &str = "scythe:skill";
const SKILL_CHAIN: u8 = 0;
const SKILL_SLASH: u8 = 1;
const SKILL_WINGS: u8 = 2;
const SKILL_SACRIFICIAL: u8 = 4;
const SKILL_COUNT: usize = 5;
const SKILL_LABELS: [&str; SKILL_COUNT] = ["CHAIN", "DEATH SLASH", "WINGS", "???", "SACRIFICIAL"];
const SKILL_NAMES: [&str; SKILL_COUNT] = [
    "CHAIN",
    "DEATH SLASH",
    "DEATH ANGEL WINGS",
    "???",
    "SACRIFICIAL",
];
const SKILL_DESC_LINES: [&[&str]; SKILL_COUNT] = [
    &[
        "Primary skill, the first chain spell.",
        "Opens a seal near you and fires a",
        "chain at the nearest mob ahead.",
        "The chain curves out, straightens on",
        "catch, and pulls the mob to the seal.",
        "Recast before 2s to lock the mob",
        "and ring it with more seals.",
    ],
    &[
        "Death Slash. A black crescent slash",
        "sweeps forward leaving a black",
        "trail behind it, hitting every mob",
        "in its path for 4 hearts.",
    ],
    &[
        "Death Angel Wings. Golden feathered",
        "wings spread from your back and let",
        "you fly. They stay anchored to your",
        "back and flap while you are flying.",
        "Cast again to pull them back in.",
    ],
    &["Not learned yet.", "Coming later."],
    &[
        "Sacrificial. A purple-black hexagram",
        "circle opens under your feet and grows",
        "to 50 blocks over 5s. Three black-purple",
        "pillars rise at its points in 4s, and",
        "black-purple fog and a black sky take",
        "over. Chains then drop 30 blocks above",
        "every mob inside the circle, pin them",
        "and pull their souls up for 5s, then",
        "retract, kill, and the pillars sink.",
    ],
];
const WHEEL_COLORS: [u32; SKILL_COUNT] = [
    0xFF3D_2B6B,
    0xFF15_151E,
    0xFF2B_2138,
    0xFF24_2424,
    0xFF4B_1A63,
];
const WHEEL_HOVER: [u32; SKILL_COUNT] = [
    0xFF6E_52CC,
    0xFF31_314D,
    0xFF4B_3B69,
    0xFF3A_3A3A,
    0xFF8B_37BD,
];
const WHEEL_ACCENT: [u32; SKILL_COUNT] = [
    0xFFC9_A8FF,
    0xFFFF_FFFF,
    0xFFC9_A8FF,
    0xFF9A_9A9A,
    0xFFE3_8BFF,
];

/// Cooldown of Death Slash after a cast, in ticks.
const SLASH_CD_TICKS: i64 = 20;
/// Cooldown of Death Angel Wings after a cast, in ticks.
const WINGS_CD_TICKS: i64 = 60;
/// Cooldown of Sacrificial, in ticks (20 minutes).
const SAC_CD_TICKS: i64 = 24000;
/// How long the Death Slash visual lives, in ticks.
const SLASH_LIFE_TICKS: i64 = 12;
/// Reach of Death Slash, in blocks.
const SLASH_RANGE: f64 = 9.0;
/// Damage of Death Slash, in health points (4 hearts).
const SLASH_DAMAGE: f32 = 8.0;
/// Final radius of the Sacrificial circle, in blocks.
const RITUAL_RADIUS: f64 = 50.0;
/// Reach of Sacrificial for the chains, in blocks.
const RITUAL_RANGE: f64 = 120.0;
/// Ticks the Sacrificial pillars take to rise from the ground portal (4 s).
const RITUAL_PILLAR_RISE_TICKS: i32 = 80;
/// Ticks the Sacrificial circle takes to grow to full size (5 s).
const RITUAL_GROW_TICKS: i64 = 100;
/// Ritual tick at which the chains spawn (the tick the circle is full).
const RITUAL_CHAIN_SPAWN_TICK: i32 = 100;
/// Ticks a drop chain takes to shoot down in a curve and attach (1 s).
const RITUAL_CHAIN_EXTEND_TICKS: i32 = 20;
/// Ritual tick at which the souls start lifting (chain attached).
const RITUAL_LIFT_START: i32 = 120;
/// Ritual tick at which the chains start retracting into their seals.
const RITUAL_CHAIN_RETRACT_TICK: i32 = 200;
/// Ticks a chain takes to retract back up into its seal (1 s).
const RITUAL_CHAIN_RETRACT_TICKS: i32 = 20;
/// Ritual tick at which the chained mobs die (chains and souls retracted).
const RITUAL_KILL_TICK: i32 = 220;
/// Ticks the pillars take to sink back into the ground after the kill (2 s).
const RITUAL_PILLAR_SINK_TICKS: i32 = 40;
/// Ticks the circle takes to shrink away after the pillars are down (2 s).
const RITUAL_SHRINK_TICKS: i32 = 40;
/// How long the Sacrificial visuals last, in ticks (15 s).
const RITUAL_FX_TICKS: i64 = 300;
/// Height above each enemy the chain seals open at, in blocks.
const RITUAL_CHAIN_HEIGHT: f64 = 30.0;
/// Most mobs one Sacrificial takes.
const RITUAL_MAX_TARGETS: usize = 64;

const COLOR_SLASH: u32 = 0xF805_050A;
const COLOR_SLASH_EDGE: u32 = 0xFF9B_6BFF;
const COLOR_WING: u32 = 0xE8FFF1CC;
const COLOR_WING_EDGE: u32 = 0xFFFFD978;
const COLOR_WING_GLOW: u32 = 0x40FFE49A;
/// Ticks the wings take to fold back into the body when cast again.
const WINGS_FOLD_TICKS: i64 = 10;
const COLOR_PILLAR: u32 = 0xD80A_0612;
const COLOR_PILLAR_GLOW: u32 = 0xFF8B_37BD;
const COLOR_SOUL: u32 = 0xFFE9_D5FF;
/// Mid layer of the wing feathers (warm ivory-gold).
const COLOR_WING_MID: u32 = 0xF4FFE7A8;
/// Small covert feathers near the arm (brightest gold).
const COLOR_WING_COVERT: u32 = 0xF8FFF6D6;
/// Sacrificial haze: near-black violet and its lighter glow.
const COLOR_HAZE: u32 = 0xFF1A0B26;
const COLOR_HAZE_LIGHT: u32 = 0xFF7A3FB8;
/// Lit face of the Sacrificial pillars.
const COLOR_PILLAR_LIT: u32 = 0xE02A1550;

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

struct SlashFx {
    start_time: i64,
    origin: [f64; 3],
    dir: [f64; 3],
}

struct WingsFx {
    start_time: i64,
    /// When the second cast started pulling the wings back in.
    fold_time: Option<i64>,
}

struct RitualFx {
    start_time: i64,
    center: [f64; 3],
    targets: Vec<EntityRef>,
}

struct Ritual {
    owner: EntityRef,
    center: [f64; 3],
    elapsed: i32,
    targets: Vec<EntityRef>,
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
    /// Skill selected on the client's wheel.
    selected: u8,
    /// Each player's selected skill as the server last heard it.
    srv_sel: Vec<(EntityRef, u8)>,
    /// Server skill cooldowns, in ticks.
    skill_cd: [i64; SKILL_COUNT],
    /// Client skill cooldowns, as a `game_time` tick.
    client_skill_cd: [i64; SKILL_COUNT],
    /// Live Death Slash visuals.
    slashes: Vec<SlashFx>,
    /// Live Death Angel Wings on the client.
    wings: Option<WingsFx>,
    /// Live Sacrificial visuals on the client.
    ritual_fx: Option<RitualFx>,
    /// Live Sacrificial on the server.
    ritual: Option<Ritual>,
    /// Setting handles for the editable cooldowns (seconds), filled at registration.
    set_chain_cd: Option<SettingKey>,
    set_slash_cd: Option<SettingKey>,
    set_wings_cd: Option<SettingKey>,
    set_sac_cd: Option<SettingKey>,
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
        selected: SKILL_CHAIN,
        srv_sel: Vec::new(),
        skill_cd: [0; SKILL_COUNT],
        client_skill_cd: [0; SKILL_COUNT],
        slashes: Vec::new(),
        wings: None,
        ritual_fx: None,
        ritual: None,
        set_chain_cd: None,
        set_slash_cd: None,
        set_wings_cd: None,
        set_sac_cd: None,
    }
}

static STATE: Mutex<State> = Mutex::new(new_state());

fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Cooldown length in ticks read from a registered setting (seconds), or `fallback`.
fn cd_ticks_from_secs(host: &dyn Host, key: Option<SettingKey>, fallback: i64) -> i64 {
    match key.and_then(|k| host.setting_f64(k).ok()) {
        Some(secs) => ((secs.max(0.0) * 20.0).round() as i64).max(0),
        None => fallback,
    }
}

/// Cooldown length in seconds read from a registered setting, or `fallback_secs`.
fn cd_secs(host: &dyn Host, key: Option<SettingKey>, fallback_secs: f64) -> f64 {
    key.and_then(|k| host.setting_f64(k).ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(fallback_secs)
}

/// Cooldown in ticks of the skill at `idx` (1 Slash, 2 Wings, 4 Sacrificial).
fn skill_cd_ticks(host: &dyn Host, idx: usize) -> i64 {
    let (key, fallback) = {
        let state = lock();
        match idx {
            1 => (state.set_slash_cd, SLASH_CD_TICKS),
            2 => (state.set_wings_cd, WINGS_CD_TICKS),
            4 => (state.set_sac_cd, SAC_CD_TICKS),
            _ => (None, 0),
        }
    };
    cd_ticks_from_secs(host, key, fallback)
}

/// A cooldown in seconds as text for the wheel: "12s", "0.5s", "20m", "1.5m".
fn fmt_secs(secs: f64) -> String {
    let s = secs.max(0.0);
    if s >= 60.0 {
        let m = s / 60.0;
        if (m - m.round()).abs() < 0.005 {
            format!("{}m", m.round() as i64)
        } else {
            format!("{:.1}m", m)
        }
    } else if (s - s.round()).abs() < 0.005 {
        format!("{}s", s.round() as i64)
    } else {
        format!("{:.1}s", s)
    }
}

/// Receives the wheel's selected skill from the client on the raw channel.
struct SkillChannel;

impl IPayloadHandler for SkillChannel {
    fn handle(
        &self,
        payload: PayloadBytes,
        context: &mut dyn IPayloadContext,
    ) -> Result<(), PayloadHandleError> {
        let Some(&b) = payload.0.first() else {
            return Ok(());
        };
        if (b as usize) >= SKILL_COUNT {
            return Ok(());
        }
        let player = context
            .player()
            .map_err(|_| PayloadHandleError::Failed("no player".into()))?;
        let me = player.entity();
        let mut state = lock();
        state.srv_sel.retain(|(e, _)| *e != me);
        state.srv_sel.push((me, b));
        Ok(())
    }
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

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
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

// --- skill visuals ---

fn push_slash(
    lines: &mut Vec<WorldLine>,
    quads: &mut Vec<WorldQuad>,
    origin: [f64; 3],
    dir: [f64; 3],
    progress: f64,
    alpha: f64,
) {
    let up = [0.0, 1.0, 0.0];
    let side = normalize(cross(dir, up));
    let center = add(origin, scale(dir, 1.5 + 5.5 * progress));
    let segments = 12usize;
    let sweep = 1.1f64;
    let mut prev_o = [0.0f64; 3];
    let mut prev_i = [0.0f64; 3];
    for k in 0..=segments {
        let a = -sweep + 2.0 * sweep * k as f64 / segments as f64;
        let radial = normalize(add(scale(dir, a.cos()), scale(side, a.sin())));
        let outer = add(center, scale(radial, 2.6));
        let inner = add(center, scale(radial, 1.7));
        if k > 0 {
            quads.push(WorldQuad::new(
                [prev_i, prev_o, outer, inner],
                with_alpha(COLOR_SLASH, alpha),
                WorldDepth::Tested,
            ));
            lines.push(WorldLine::new(
                prev_o,
                outer,
                with_alpha(COLOR_SLASH_EDGE, alpha * 0.9),
                2.0,
                WorldDepth::Tested,
            ));
        }
        prev_o = outer;
        prev_i = inner;
    }
}

/// One feather: a pointed quad from `base` along `dir` for `len` blocks with a
/// gold shaft and gold side edges.
fn push_feather(
    lines: &mut Vec<WorldLine>,
    quads: &mut Vec<WorldQuad>,
    pt: &dyn Fn(f64, f64, f64) -> [f64; 3],
    base: [f64; 2],
    dir: [f64; 2],
    len: f64,
    half_w: f64,
    d: f64,
    color: u32,
    edge: u32,
    alpha: f64,
    shaft: bool,
) {
    let side = [-dir[1], dir[0]];
    let tip = [base[0] + dir[0] * len, base[1] + dir[1] * len];
    let tw = half_w * 0.16;
    let l0 = pt(base[0] - side[0] * half_w, base[1] - side[1] * half_w, d);
    let r0 = pt(base[0] + side[0] * half_w, base[1] + side[1] * half_w, d);
    let r1 = pt(tip[0] + side[0] * tw, tip[1] + side[1] * tw, d);
    let l1 = pt(tip[0] - side[0] * tw, tip[1] - side[1] * tw, d);
    quads.push(WorldQuad::new(
        [l0, r0, r1, l1],
        with_alpha(color, alpha),
        WorldDepth::Tested,
    ));
    lines.push(WorldLine::new(l0, l1, with_alpha(edge, alpha * 0.6), 1.2, WorldDepth::Tested));
    lines.push(WorldLine::new(r0, r1, with_alpha(edge, alpha * 0.6), 1.2, WorldDepth::Tested));
    if shaft {
        lines.push(WorldLine::new(
            pt(base[0], base[1], d),
            pt(tip[0], tip[1], d),
            with_alpha(edge, alpha * 0.85),
            1.6,
            WorldDepth::Tested,
        ));
    }
}

/// Solid layered golden wings (WING_LAYER_V2). They root on the shoulder
/// blades just outside the torso, sweep back away from the body so they never
/// cut through it, and are built as three stacked rows of pointed feathers
/// (long primaries, shorter secondaries, small coverts) over an arm ribbon.
fn push_wings(
    lines: &mut Vec<WorldLine>,
    quads: &mut Vec<WorldQuad>,
    feet: [f64; 3],
    forward: [f64; 3],
    age: f64,
    flying: bool,
    time: f64,
    fold: f64,
) {
    let up = [0.0, 1.0, 0.0];
    let f = normalize([forward[0], 0.0, forward[2]]);
    let right = normalize(cross(f, up));
    let foldc = fold.clamp(0.0, 1.0);
    let spread = (age / 10.0).min(1.0) * (1.0 - foldc);
    if spread <= 0.01 {
        return;
    }
    let alpha = (0.98 * (1.0 - foldc * foldc)).clamp(0.0, 1.0);
    // Anchor on the shoulder blades. The torso is 0.6 wide, so 0.36 behind
    // the feet centre is just outside the back, never inside it.
    let back = [feet[0] - f[0] * 0.36, feet[1] + 1.28, feet[2] - f[2] * 0.36];
    let flap_ang = if flying {
        0.20 + (time * 0.45).sin() * 0.55
    } else {
        0.10 + (time * 0.08).sin() * 0.10
    };
    let (sf, cf) = flap_ang.sin_cos();
    let sweep = 0.58f64;
    let (ss, cs) = sweep.sin_cos();
    for &s in &[-1.0f64, 1.0] {
        let rs = scale(right, s);
        let oc = add(scale(rs, cf), scale(up, sf));
        let uc = add(scale(up, cf), scale(rs, -sf));
        // Outward wing axis: out to the side and swept back off the body.
        let wa = add(scale(oc, cs), scale(f, -ss));
        let root0 = add(back, scale(rs, 0.16 * spread));
        let pt = |a: f64, b: f64, d: f64| -> [f64; 3] {
            let a = a * spread;
            let b = b * spread;
            let d = d * spread;
            [
                root0[0] + wa[0] * a + uc[0] * b - f[0] * d,
                root0[1] + wa[1] * a + uc[1] * b - f[1] * d,
                root0[2] + wa[2] * a + uc[2] * b - f[2] * d,
            ]
        };
        // Arm bone: shoulder -> raised wrist -> outer tip.
        let r0 = [0.05f64, 0.00f64];
        let wrist = [0.82f64, 0.84f64];
        let tipc = [2.10f64, 0.56f64];
        let bez = |t: f64| -> [f64; 2] {
            let u = 1.0 - t;
            [
                u * u * r0[0] + 2.0 * u * t * wrist[0] + t * t * tipc[0],
                u * u * r0[1] + 2.0 * u * t * wrist[1] + t * t * tipc[1],
            ]
        };
        // Soft golden halo behind the whole wing.
        quads.push(WorldQuad::new(
            [
                pt(-0.10, -0.55, 0.16),
                pt(2.45, -0.75, 0.16),
                pt(2.55, 1.45, 0.16),
                pt(-0.05, 0.95, 0.16),
            ],
            with_alpha(COLOR_WING_GLOW, alpha * 0.30),
            WorldDepth::Tested,
        ));
        // Arm ribbon: a tapered strip along the bone, gold edges.
        let mut prev_pair: Option<([f64; 3], [f64; 3])> = None;
        for k in 0..=10 {
            let t = k as f64 / 10.0;
            let p = bez(t);
            let d = [
                2.0 * (1.0 - t) * (wrist[0] - r0[0]) + 2.0 * t * (tipc[0] - wrist[0]),
                2.0 * (1.0 - t) * (wrist[1] - r0[1]) + 2.0 * t * (tipc[1] - wrist[1]),
            ];
            let dl = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-6);
            let nrm = [-d[1] / dl, d[0] / dl];
            let w = (0.14 - 0.055 * t).max(0.05);
            let hi = pt(p[0] + nrm[0] * w, p[1] + nrm[1] * w, 0.02);
            let lo = pt(p[0] - nrm[0] * w, p[1] - nrm[1] * w, 0.02);
            if let Some((ph, pl)) = prev_pair {
                quads.push(WorldQuad::new(
                    [pl, ph, hi, lo],
                    with_alpha(COLOR_WING_MID, alpha),
                    WorldDepth::Tested,
                ));
                lines.push(WorldLine::new(ph, hi, with_alpha(COLOR_WING_EDGE, alpha), 2.0, WorldDepth::Tested));
                lines.push(WorldLine::new(pl, lo, with_alpha(COLOR_WING_EDGE, alpha * 0.7), 1.6, WorldDepth::Tested));
            }
            prev_pair = Some((hi, lo));
        }
        // Primaries: long flight feathers hanging down and outward.
        let prim = 11usize;
        for i in 0..prim {
            let t = 0.20 + 0.80 * i as f64 / (prim - 1) as f64;
            let p = bez(t);
            let theta = 0.22 + 1.02 * t;
            let (st, ct) = theta.sin_cos();
            let len = (0.55 + 1.05 * t.powf(1.15)) * (1.0 - 0.10 * t);
            let hw = 0.10 + 0.06 * t;
            push_feather(lines, quads, &pt, [p[0], p[1]], [st, -ct], len, hw, 0.10, COLOR_WING, COLOR_WING_EDGE, alpha, true);
        }
        // Secondaries: a shorter, brighter layer in front of the primaries.
        let sec = 9usize;
        for i in 0..sec {
            let t = 0.04 + 0.78 * i as f64 / (sec - 1) as f64;
            let p = bez(t);
            let theta = 0.16 + 0.92 * t;
            let (st, ct) = theta.sin_cos();
            let len = 0.42 + 0.80 * t;
            push_feather(lines, quads, &pt, [p[0] - 0.05, p[1] + 0.02], [st, -ct], len, 0.11 + 0.03 * t, 0.06, COLOR_WING_MID, COLOR_WING_EDGE, alpha, true);
        }
        // Coverts: small bright feathers hugging the arm.
        let cov = 8usize;
        for i in 0..cov {
            let t = 0.02 + 0.62 * i as f64 / (cov - 1) as f64;
            let p = bez(t);
            let theta = 0.35 + 0.75 * t;
            let (st, ct) = theta.sin_cos();
            let len = 0.24 + 0.36 * t;
            push_feather(lines, quads, &pt, [p[0] - 0.02, p[1] + 0.04], [st, -ct], len, 0.09, 0.03, COLOR_WING_COVERT, COLOR_WING_EDGE, alpha, false);
        }
        // Shoulder tuft: short feathers lying against the back so the wing
        // reads as rooted in the body, not floating beside it.
        for j in 0..3 {
            let off = (j as f64 - 1.0) * 0.09;
            let dx = 0.10 + 0.10 * j as f64;
            let dl = (dx * dx + 1.0).sqrt();
            push_feather(lines, quads, &pt, [0.02 + off * 0.3, 0.06], [dx / dl, -1.0 / dl], 0.32 - 0.04 * j as f64, 0.08, 0.0, COLOR_WING_COVERT, COLOR_WING_EDGE, alpha, false);
        }
    }
}

/// A camera-facing textured-free puff used for the Sacrificial haze.
fn push_billboard(
    quads: &mut Vec<WorldQuad>,
    center: [f64; 3],
    eye: [f64; 3],
    half_w: f64,
    half_h: f64,
    color: u32,
) {
    let to_eye = normalize([eye[0] - center[0], eye[1] - center[1], eye[2] - center[2]]);
    let right = normalize(cross([0.0, 1.0, 0.0], to_eye));
    let up = normalize(cross(to_eye, right));
    let p = |su: f64, sv: f64| -> [f64; 3] {
        [
            center[0] + right[0] * half_w * su + up[0] * half_h * sv,
            center[1] + right[1] * half_w * su + up[1] * half_h * sv,
            center[2] + right[2] * half_w * su + up[2] * half_h * sv,
        ]
    };
    quads.push(WorldQuad::new(
        [p(-1.0, 1.0), p(-1.0, -1.0), p(1.0, -1.0), p(1.0, 1.0)],
        color,
        WorldDepth::Tested,
    ));
}

/// A small light seal that opens 30 blocks up and fires a chain down.
fn push_drop_seal(
    lines: &mut Vec<WorldLine>,
    quads: &mut Vec<WorldQuad>,
    center: [f64; 3],
    radius: f64,
    rot: f64,
    alpha: f64,
    time: f64,
) {
    let u = [1.0, 0.0, 0.0];
    let v = [0.0, 0.0, 1.0];
    let pulse = 1.0 + 0.05 * (time * 0.3).sin();
    push_ring(lines, center, u, v, radius * pulse, 20, with_alpha(COLOR_SEAL, alpha), 2.2);
    push_ring(lines, center, u, v, radius * 0.80 * pulse, 16, with_alpha(COLOR_PILLAR_GLOW, alpha * 0.8), 2.0);
    for k in 0..8 {
        let ang = rot + TAU * k as f64 / 8.0;
        let p0 = plane_point(center, u, v, radius * 0.82, ang);
        let p1 = plane_point(center, u, v, radius * 1.10, ang + 0.12);
        lines.push(WorldLine::new(p0, p1, with_alpha(COLOR_GLYPH, alpha * 0.9), 1.6, WorldDepth::Tested));
    }
    push_plane_quad(quads, center, u, v, radius * 0.42, with_alpha(COLOR_SEAL_DIM, alpha * 0.35));
    push_plane_quad(quads, center, u, v, radius * 0.16, with_alpha(COLOR_ORB, alpha));
    push_ring(lines, center, u, v, radius * 0.24, 12, with_alpha(COLOR_ORB, alpha), 2.6);
}

/// Ground mist and drifting violet haze filling the Sacrificial circle.
fn push_ritual_haze(
    quads: &mut Vec<WorldQuad>,
    center: [f64; 3],
    radius: f64,
    alpha: f64,
    time: f64,
    eye: [f64; 3],
) {
    let u = [1.0, 0.0, 0.0];
    let v = [0.0, 0.0, 1.0];
    // Two wide flat veils on the floor: a dark one and a faint violet one.
    push_plane_quad(quads, [center[0], center[1] + 0.04, center[2]], u, v, radius * 0.98, with_alpha(COLOR_HAZE, alpha * 0.16));
    push_plane_quad(quads, [center[0], center[1] + 0.30, center[2]], u, v, radius * 0.72, with_alpha(COLOR_HAZE_LIGHT, alpha * 0.07));
    // Low drifting puffs across the disc.
    for k in 0..18 {
        let fk = k as f64;
        let ang = TAU * fk / 18.0 + time * 0.02;
        let rr = radius * (0.35 + 0.55 * frac(mix((k as u64 * 7 + 3) ^ 0xA11)));
        let cy = center[1] + 0.12 + 0.55 * (0.5 + 0.5 * (time * 0.05 + fk * 1.3).sin());
        let c = [center[0] + ang.cos() * rr, cy, center[2] + ang.sin() * rr];
        let half = radius * (0.06 + 0.05 * frac(mix(k as u64 + 91)));
        let a = alpha * (0.05 + 0.05 * (time * 0.09 + fk).sin().abs());
        push_billboard(quads, c, eye, half, half * 0.6, with_alpha(COLOR_HAZE, a));
    }
    // Taller mist billboards standing around the rim.
    for k in 0..12 {
        let ang = TAU * k as f64 / 12.0 - time * 0.01;
        let rr = radius * 0.92;
        let cy = center[1] + 2.0 + 1.4 * (time * 0.07 + k as f64).sin();
        let c = [center[0] + ang.cos() * rr, cy, center[2] + ang.sin() * rr];
        push_billboard(quads, c, eye, radius * 0.14, 3.0, with_alpha(COLOR_HAZE, alpha * 0.10));
    }
}

/// Violet haze climbing around one pillar.
fn push_pillar_haze(
    quads: &mut Vec<WorldQuad>,
    base: [f64; 3],
    height: f64,
    alpha: f64,
    time: f64,
    eye: [f64; 3],
    k: usize,
) {
    for i in 0..8 {
        let fi = i as f64;
        let wob = (time * 0.06 + fi * 1.1 + k as f64 * 2.3).sin();
        let y = base[1] + height * (0.06 + 0.88 * frac(mix((k * 13 + i) as u64 + 7)));
        let c = [
            base[0] + wob * 1.2,
            y,
            base[2] + (time * 0.05 + fi * 2.0 + k as f64).cos() * 1.2,
        ];
        let a = alpha * (0.10 + 0.05 * (time * 0.12 + fi).sin());
        push_billboard(quads, c, eye, 2.6 + 0.8 * wob, 2.2, with_alpha(COLOR_HAZE_LIGHT, a));
    }
}

fn push_ritual_circle(lines: &mut Vec<WorldLine>, center: [f64; 3], radius: f64, alpha: f64, time: f64) {
    let u = [1.0, 0.0, 0.0];
    let v = [0.0, 0.0, 1.0];
    let breathe = 1.0 + 0.02 * (time * 0.15).sin();
    let r = radius * breathe;
    push_ring(lines, center, u, v, r, 72, with_alpha(COLOR_PILLAR_GLOW, alpha), 3.0);
    push_ring(lines, center, u, v, r * 0.93, 64, with_alpha(COLOR_SEAL, alpha), 2.0);
    push_ring(lines, center, u, v, r * 0.62, 56, with_alpha(COLOR_SEAL_DIM, alpha), 1.8);
    push_ring(lines, center, u, v, r * 0.38, 48, with_alpha(COLOR_SEAL, alpha), 1.6);
    push_ring(lines, center, u, v, r * 0.10, 24, with_alpha(COLOR_SEAL_DIM, alpha), 2.0);
    // Thick low-alpha bands standing in for the haze bloom on the floor.
    push_ring(lines, center, u, v, r * 1.02, 72, with_alpha(COLOR_SEAL_DIM, alpha * 0.16), 16.0);
    push_ring(lines, center, u, v, r * 0.70, 64, with_alpha(COLOR_PILLAR_GLOW, alpha * 0.10), 22.0);
    // Two overlapping triangles: the hexagram from the reference circle.
    for &phase in &[0.0f64, TAU / 6.0] {
        for k in 0..3 {
            let a0 = phase + TAU * k as f64 / 3.0 + time * 0.02;
            let a1 = a0 + TAU / 3.0;
            let p0 = plane_point(center, u, v, r * 0.9, a0);
            let p1 = plane_point(center, u, v, r * 0.9, a1);
            lines.push(WorldLine::new(p0, p1, with_alpha(COLOR_SEAL, alpha), 2.4, WorldDepth::Tested));
        }
    }
    for k in 0..48 {
        let ang = TAU * k as f64 / 48.0;
        push_rune(lines, center, u, v, r * 0.80, ang, with_alpha(COLOR_GLYPH, alpha * 0.8), 1.3);
    }
}

/// A tapered black-purple pillar: octagonal fluted shaft with a flared foot
/// and a crown, glowing corner edges, pulsing rune bands, a helix winding up
/// the shaft and a floating crystal on top.
fn push_pillar(
    lines: &mut Vec<WorldLine>,
    quads: &mut Vec<WorldQuad>,
    base: [f64; 3],
    height: f64,
    width: f64,
    alpha: f64,
    time: f64,
) {
    let sides = 8usize;
    let segs = 6usize;
    let pulse = 0.55 + 0.45 * (time * 0.16 + base[0] * 0.5).sin();
    let hw0 = width * 0.5;
    let hw1 = width * 0.14;
    let rad = |t: f64| -> f64 {
        let w = hw0 * 1.15 + (hw1 - hw0 * 1.15) * t;
        if t > 0.88 {
            w + hw0 * 0.30 * (t - 0.88) / 0.12
        } else {
            w
        }
    };
    let corner = |k: usize, t: f64| -> [f64; 3] {
        let a = TAU * k as f64 / sides as f64 + 0.39;
        let r = rad(t);
        [base[0] + a.cos() * r, base[1] + height * t, base[2] + a.sin() * r]
    };
    for sgm in 0..segs {
        let t0 = sgm as f64 / segs as f64;
        let t1 = (sgm + 1) as f64 / segs as f64;
        for k in 0..sides {
            let k1 = (k + 1) % sides;
            let lit = if (k + sgm) % 2 == 0 { COLOR_PILLAR } else { COLOR_PILLAR_LIT };
            quads.push(WorldQuad::new(
                [corner(k, t0), corner(k1, t0), corner(k1, t1), corner(k, t1)],
                with_alpha(lit, alpha * (0.80 + 0.10 * ((sgm as f64) * 0.7).sin())),
                WorldDepth::Tested,
            ));
        }
    }
    for k in 0..sides {
        let mut prev = corner(k, 0.0);
        for sgm in 1..=6 {
            let cur = corner(k, sgm as f64 / 6.0);
            lines.push(WorldLine::new(prev, cur, with_alpha(COLOR_PILLAR_GLOW, alpha * pulse * 0.85), 2.4, WorldDepth::Tested));
            prev = cur;
        }
    }
    for &t in &[0.12f64, 0.34, 0.56, 0.76, 0.90] {
        let r = rad(t) * 1.04;
        push_ring(lines, [base[0], base[1] + height * t, base[2]], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], r, 16, with_alpha(COLOR_PILLAR_GLOW, alpha * pulse), 2.2);
    }
    let mut prev = [0.0f64; 3];
    for i in 0..=48 {
        let t = i as f64 / 48.0;
        let a = t * TAU * 2.0 + time * 0.06 + base[2];
        let r = rad(t) * 1.06;
        let p = [base[0] + a.cos() * r, base[1] + height * t, base[2] + a.sin() * r];
        if i > 0 {
            lines.push(WorldLine::new(prev, p, with_alpha(COLOR_GLYPH, alpha * 0.75), 2.0, WorldDepth::Tested));
        }
        prev = p;
    }
    push_ring(lines, [base[0], base[1] + 0.06, base[2]], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], hw0 * 2.0, 24, with_alpha(COLOR_PILLAR_GLOW, alpha * 0.8), 3.0);
    // Floating crystal above the top, slowly spinning and bobbing.
    let bob = 1.4 + 0.30 * (time * 0.09 + base[0] * 0.3).sin();
    let top = [base[0], base[1] + height + bob, base[2]];
    let spin = time * 0.07;
    let cr = width * 0.42;
    let ch = cr * 1.9;
    for j in 0..2 {
        let a = spin + j as f64 * TAU / 4.0;
        let u = [a.cos(), 0.0, a.sin()];
        let tip = [top[0], top[1] + ch, top[2]];
        let bot = [top[0], top[1] - ch, top[2]];
        let l = [top[0] - u[0] * cr, top[1], top[2] - u[2] * cr];
        let r = [top[0] + u[0] * cr, top[1], top[2] + u[2] * cr];
        let col = with_alpha(COLOR_PILLAR_GLOW, alpha * (0.55 + 0.25 * pulse));
        quads.push(WorldQuad::new([l, r, tip, tip], col, WorldDepth::Tested));
        quads.push(WorldQuad::new([r, l, bot, bot], col, WorldDepth::Tested));
        lines.push(WorldLine::new(l, tip, with_alpha(COLOR_GLYPH, alpha * 0.8), 1.8, WorldDepth::Tested));
        lines.push(WorldLine::new(r, tip, with_alpha(COLOR_GLYPH, alpha * 0.8), 1.8, WorldDepth::Tested));
        lines.push(WorldLine::new(l, bot, with_alpha(COLOR_GLYPH, alpha * 0.8), 1.8, WorldDepth::Tested));
        lines.push(WorldLine::new(r, bot, with_alpha(COLOR_GLYPH, alpha * 0.8), 1.8, WorldDepth::Tested));
    }
    push_ring(lines, top, [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], cr * 1.8, 18, with_alpha(COLOR_PILLAR_GLOW, alpha * pulse * 0.7), 2.0);
}

/// Living non-player mobs within `range` of `center` (feet positions).
fn gather_mobs(host: &dyn Host, me: EntityRef, center: [f64; 3], range: f64) -> Vec<EntityRef> {
    let mut out = Vec::new();
    let Some(level) = me.level(host) else {
        return out;
    };
    let min = [center[0] - range, center[1] - range, center[2] - range];
    let max = [center[0] + range, center[1] + range, center[2] + range];
    let _ = level.visit_entities_in(host, min, max, &mut |entity| {
        if out.len() >= RITUAL_MAX_TARGETS {
            return ControlFlow::Break(());
        }
        if entity == me || entity.is_alive(host) != Some(true) {
            return ControlFlow::Continue(());
        }
        if host.living(entity).map_or(true, |l| l.player(host).is_some()) {
            return ControlFlow::Continue(());
        }
        let Some(pos) = entity.position(host) else {
            return ControlFlow::Continue(());
        };
        let dx = pos[0] - center[0];
        let dy = pos[1] - center[1];
        let dz = pos[2] - center[2];
        if dx * dx + dy * dy + dz * dz <= range * range {
            out.push(entity);
        }
        ControlFlow::Continue(())
    });
    out
}

/// Client-side Sacrificial targets: every living tracked mob in range. A
/// client only knows `living` for the local player, so players are also
/// filtered out by entity type here (the old filter dropped every mob).
fn gather_mobs_client(host: &dyn Host, me: EntityRef, center: [f64; 3], range: f64) -> Vec<EntityRef> {
    let mut out = Vec::new();
    let Some(level) = me.level(host) else {
        return out;
    };
    let min = [center[0] - range, center[1] - range, center[2] - range];
    let max = [center[0] + range, center[1] + range, center[2] + range];
    let _ = level.visit_entities_in(host, min, max, &mut |entity| {
        if out.len() >= RITUAL_MAX_TARGETS {
            return ControlFlow::Break(());
        }
        if entity == me || entity.is_alive(host) != Some(true) {
            return ControlFlow::Continue(());
        }
        if host.living(entity).and_then(|l| l.player(host)).is_some() {
            return ControlFlow::Continue(());
        }
        if entity.kind(host).and_then(|k| k.id(host)).map_or(false, |id| id.as_str() == "minecraft:player") {
            return ControlFlow::Continue(());
        }
        let Some(pos) = entity.position(host) else {
            return ControlFlow::Continue(());
        };
        let dx = pos[0] - center[0];
        let dy = pos[1] - center[1];
        let dz = pos[2] - center[2];
        if dx * dx + dy * dy + dz * dz <= range * range {
            out.push(entity);
        }
        ControlFlow::Continue(())
    });
    out
}

/// Whether `pos` is inside the Sacrificial circle on the ground (horizontal
/// distance from `center` within `radius`).
fn inside_circle(center: [f64; 3], pos: [f64; 3], radius: f64) -> bool {
    let dx = pos[0] - center[0];
    let dz = pos[2] - center[2];
    dx * dx + dz * dz <= radius * radius
}

// --- server skill casts ---

fn server_skill_cast(
    server: &mut dyn ServerHost,
    player: PlayerRef,
    me: EntityRef,
    look: [f64; 3],
    feet: [f64; 3],
    sel: u8,
) {
    let idx = sel as usize;
    if idx >= SKILL_COUNT {
        return;
    }
    {
        let state = lock();
        if state.skill_cd[idx] > 0 {
            return;
        }
    }
    let cd = {
        let h: &dyn Host = &*server;
        skill_cd_ticks(h, idx)
    };
    match sel {
        SKILL_SLASH => {
            let mut targets: Vec<EntityRef> = Vec::new();
            let flat = normalize([look[0], 0.0, look[2]]);
            {
                let h: &dyn Host = &*server;
                if let Some(level) = me.level(h) {
                    let min = [feet[0] - SLASH_RANGE, feet[1] - 2.0, feet[2] - SLASH_RANGE];
                    let max = [feet[0] + SLASH_RANGE, feet[1] + 4.0, feet[2] + SLASH_RANGE];
                    let _ = level.visit_entities_in(h, min, max, &mut |e| {
                        if e == me || e.is_alive(h) != Some(true) {
                            return ControlFlow::Continue(());
                        }
                        if h.living(e).map_or(true, |l| l.player(h).is_some()) {
                            return ControlFlow::Continue(());
                        }
                        if let Some(p) = e.position(h) {
                            let dx = p[0] - feet[0];
                            let dz = p[2] - feet[2];
                            let d = (dx * dx + dz * dz).sqrt();
                            if d <= SLASH_RANGE && (dx * flat[0] + dz * flat[2]) / d.max(1e-6) > 0.45 {
                                targets.push(e);
                            }
                        }
                        ControlFlow::Continue(())
                    });
                }
            }
            lock().skill_cd[idx] = cd;
            for t in targets {
                let _ = t.hurt(server, "minecraft:player_attack", SLASH_DAMAGE, None, Some(me));
            }
        }
        SKILL_WINGS => {
            let ab = {
                let h: &dyn Host = &*server;
                player.abilities(h)
            };
            if let Some(mut ab) = ab {
                let on = !(ab.flying && ab.may_fly);
                ab.flying = on;
                ab.may_fly = on;
                let _ = player.set_abilities(server, ab);
                lock().skill_cd[idx] = cd;
            }
        }
        SKILL_SACRIFICIAL => {
            let targets = {
                let h: &dyn Host = &*server;
                gather_mobs(h, me, feet, RITUAL_RANGE)
            };
            let mut state = lock();
            state.skill_cd[idx] = cd;
            state.ritual = Some(Ritual {
                owner: me,
                center: feet,
                elapsed: 0,
                targets,
            });
        }
        _ => {}
    }
}

fn server_skill_tick(server: &mut dyn ServerHost) {
    {
        let mut state = lock();
        for i in 1..SKILL_COUNT {
            if state.skill_cd[i] > 0 {
                state.skill_cd[i] -= 1;
            }
        }
    }
    let r_opt = { lock().ritual.take() };
    let Some(mut r) = r_opt else {
        return;
    };
    r.elapsed += 1;
    let mut finished = false;
    // Chains attach at RITUAL_CHAIN_SPAWN_TICK (the circle is full) and hold
    // until the kill: every mob inside the circle is pinned in place (no
    // gravity, zero velocity) while its soul is lifted. Mobs outside the
    // circle are left alone, and a pinned mob that ends up outside is released.
    if r.elapsed >= RITUAL_CHAIN_SPAWN_TICK && r.elapsed < RITUAL_KILL_TICK {
        for &t in &r.targets {
            let (alive, pos) = {
                let h: &dyn Host = &*server;
                (t.is_alive(h) == Some(true), t.position(h))
            };
            if !alive {
                continue;
            }
            let inside = pos.map_or(false, |p| inside_circle(r.center, p, RITUAL_RADIUS));
            if inside {
                let _ = t.set_no_gravity(server, true);
                let _ = t.set_delta_movement(server, [0.0, 0.0, 0.0]);
                let _ = t.sync_velocity(server);
            } else {
                let _ = t.set_no_gravity(server, false);
            }
        }
    } else if r.elapsed == RITUAL_KILL_TICK {
        // Kill only the mobs still inside the circle, once the chains and
        // souls have finished retracting.
        for &t in &r.targets {
            let (alive, pos) = {
                let h: &dyn Host = &*server;
                (t.is_alive(h) == Some(true), t.position(h))
            };
            if alive {
                let inside = pos.map_or(false, |p| inside_circle(r.center, p, RITUAL_RADIUS));
                if inside {
                    let _ = t.kill(server);
                }
                let _ = t.set_no_gravity(server, false);
            }
        }
    } else if r.elapsed as i64 > RITUAL_FX_TICKS + 40 {
        for &t in &r.targets {
            let alive = {
                let h: &dyn Host = &*server;
                t.is_alive(h) == Some(true)
            };
            if alive {
                let _ = t.set_no_gravity(server, false);
            }
        }
        finished = true;
    }
    if !finished {
        lock().ritual = Some(r);
    }
}

// --- client skill casts ---

fn client_skill_cast(
    host: &mut dyn ClientHost,
    me: EntityRef,
    look: [f64; 3],
    feet: [f64; 3],
    sel: u8,
    now: i64,
) {
    let idx = sel as usize;
    if idx >= SKILL_COUNT {
        return;
    }
    {
        let state = lock();
        if state.client_skill_cd[idx] > now {
            return;
        }
    }
    let cd = {
        let h: &dyn Host = host;
        skill_cd_ticks(h, idx)
    };
    match sel {
        SKILL_SLASH => {
            let flat = normalize([look[0], 0.0, look[2]]);
            let mut state = lock();
            state.client_skill_cd[idx] = now + cd;
            state.slashes.push(SlashFx {
                start_time: now,
                origin: feet,
                dir: flat,
            });
        }
        SKILL_WINGS => {
            let mut state = lock();
            state.client_skill_cd[idx] = now + cd;
            let folding = state.wings.as_ref().map_or(false, |w| w.fold_time.is_some());
            if state.wings.is_some() && !folding {
                if let Some(ref mut w) = state.wings {
                    w.fold_time = Some(now);
                }
            } else {
                state.wings = Some(WingsFx { start_time: now, fold_time: None });
            }
        }
        SKILL_SACRIFICIAL => {
            let targets = {
                let h: &dyn Host = host;
                gather_mobs_client(h, me, feet, RITUAL_RANGE)
            };
            let mut state = lock();
            state.client_skill_cd[idx] = now + cd;
            state.ritual_fx = Some(RitualFx {
                start_time: now,
                center: feet,
                targets,
            });
        }
        _ => {}
    }
}

// --- skill wheel (client screen) ---

fn wheel_geom(w: f32, h: f32) -> (f32, f32, f32) {
    let r = (h * 0.38).min(w * 0.30).max(40.0);
    (w * 0.40, h * 0.5, r)
}

fn wheel_hit(w: f32, h: f32, mouse: [f32; 2]) -> Option<usize> {
    let (cx, cy, r) = wheel_geom(w, h);
    let dx = mouse[0] - cx;
    let dy = mouse[1] - cy;
    let d = (dx * dx + dy * dy).sqrt();
    if d > r || d < r * 0.30 {
        return None;
    }
    let mut a = dx.atan2(-dy);
    if a < 0.0 {
        a += TAU_F;
    }
    let idx = (a / (TAU_F / SKILL_COUNT as f32)).floor() as usize % SKILL_COUNT;
    Some(idx)
}

fn tri_quad(tris: &mut Vec<[GuiVertex; 3]>, q: [[f32; 2]; 4], color: u32) {
    let v = |p: [f32; 2]| GuiVertex { pos: p, argb: color };
    tris.push([v(q[0]), v(q[1]), v(q[2])]);
    tris.push([v(q[0]), v(q[2]), v(q[3])]);
}

fn draw_wheel(
    draw: &mut dyn DrawContext,
    w: f32,
    h: f32,
    mouse: [f32; 2],
    sel: u8,
    cd: [i64; SKILL_COUNT],
    cd_text: &[String; SKILL_COUNT],
) {
    let (cx, cy, r) = wheel_geom(w, h);
    let hovered = wheel_hit(w, h, mouse);
    draw.fill([0.0, 0.0, w, h], 0x9900_0000);
    let segs = 10usize;
    let mut tris: Vec<[GuiVertex; 3]> = Vec::new();
    let slice = TAU_F / SKILL_COUNT as f32;
    for i in 0..SKILL_COUNT {
        let a0 = i as f32 * slice;
        let a1 = a0 + slice;
        let col = if hovered == Some(i) || sel as usize == i {
            WHEEL_HOVER[i]
        } else {
            WHEEL_COLORS[i]
        };
        let center = GuiVertex { pos: [cx, cy], argb: col };
        let mut prev = GuiVertex {
            pos: [cx + (r - 2.0) * a0.sin(), cy - (r - 2.0) * a0.cos()],
            argb: col,
        };
        for k in 1..=segs {
            let a = a0 + (a1 - a0) * k as f32 / segs as f32;
            let cur = GuiVertex {
                pos: [cx + (r - 2.0) * a.sin(), cy - (r - 2.0) * a.cos()],
                argb: col,
            };
            tris.push([center, prev, cur]);
            prev = cur;
        }
    }
    // Centre disc with the open book.
    let cr = r * 0.30;
    let cc = GuiVertex { pos: [cx, cy], argb: 0xFF14_101E };
    let mut prev_c = GuiVertex {
        pos: [cx + cr, cy],
        argb: 0xFF14_101E,
    };
    for k in 1..=28 {
        let a = TAU_F * k as f32 / 28.0;
        let cur = GuiVertex {
            pos: [cx + cr * a.cos(), cy + cr * a.sin()],
            argb: 0xFF14_101E,
        };
        tris.push([cc, prev_c, cur]);
        prev_c = cur;
    }
    let page = 0xFFE9_E1FF;
    let cover = 0xFF6E_52CC;
    tri_quad(
        &mut tris,
        [
            [cx - 26.0, cy - 12.0],
            [cx - 2.5, cy - 6.0],
            [cx - 2.5, cy + 14.0],
            [cx - 26.0, cy + 8.0],
        ],
        page,
    );
    tri_quad(
        &mut tris,
        [
            [cx + 26.0, cy - 12.0],
            [cx + 2.5, cy - 6.0],
            [cx + 2.5, cy + 14.0],
            [cx + 26.0, cy + 8.0],
        ],
        page,
    );
    tri_quad(
        &mut tris,
        [
            [cx - 27.0, cy - 14.0],
            [cx - 2.0, cy - 8.0],
            [cx - 2.0, cy - 5.0],
            [cx - 27.0, cy - 11.0],
        ],
        cover,
    );
    tri_quad(
        &mut tris,
        [
            [cx + 27.0, cy - 14.0],
            [cx + 2.0, cy - 8.0],
            [cx + 2.0, cy - 5.0],
            [cx + 27.0, cy - 11.0],
        ],
        cover,
    );
    tri_quad(
        &mut tris,
        [
            [cx - 1.5, cy - 20.0],
            [cx + 1.5, cy - 20.0],
            [cx + 1.5, cy + 15.0],
            [cx - 1.5, cy + 15.0],
        ],
        0xFF3A_2B66,
    );
    let _ = draw.draw_gui(&mut |canvas| canvas.triangles(&tris));
    // Slice labels.
    for i in 0..SKILL_COUNT {
        let a = (i as f32 + 0.5) * slice;
        let lx = cx + r * 0.66 * a.sin();
        let ly = cy - r * 0.66 * a.cos();
        let tw = draw.text_width(SKILL_LABELS[i]);
        draw.text(SKILL_LABELS[i], [lx - tw * 0.5, ly - 4.0], 0xFFFF_FFFF, true);
    }
    let title = "SCYTHE SKILLS";
    let tw = draw.text_width(title);
    draw.text_scaled(title, [cx - tw * 0.62, cy - r - 28.0], 1.2, 0xFFFF_FFFF, true);
    // Info panel on the right.
    let show = hovered.unwrap_or(sel as usize);
    let px = cx + r + 18.0;
    let pw = 168.0;
    let py = cy - 78.0;
    let ph = 152.0;
    draw.fill([px, py, pw, ph], 0xD008_0812);
    draw.text(SKILL_NAMES[show], [px + 8.0, py + 8.0], WHEEL_ACCENT[show], true);
    let mut ty = py + 24.0;
    for line in SKILL_DESC_LINES[show] {
        draw.text_scaled(line, [px + 8.0, ty], 0.75, 0xFFE8_E0F4, false);
        ty += 10.0;
    }
    let cd_line = format!("COOLDOWN: {}", cd_text[show]);
    draw.text_scaled(&cd_line, [px + 8.0, py + ph - 34.0], 0.8, 0xFFC9_A8FF, false);
    let rem = cd[show];
    if rem > 0 {
        let s = (rem as f64 / 20.0).ceil() as i64;
        let line = format!("ON COOLDOWN: {}s", s.max(0));
        draw.text_scaled(&line, [px + 8.0, py + ph - 22.0], 0.8, 0xFF9A_9AAA, false);
    } else {
        draw.text_scaled("READY", [px + 8.0, py + ph - 22.0], 0.8, 0xFF6B_E07A, false);
    }
    draw.text_scaled(
        "Click a slice to equip - Esc closes",
        [8.0, h - 16.0],
        0.9,
        0xFFD0_C8E8,
        false,
    );
}

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    /// Registers the raw skill channel the wheel sends on and the editable cooldown settings.
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        {
            let mut reg = r.payload_handlers();
            let mut pr = reg.registrar("1");
            pr.play_raw(PayloadId(CHANNEL.to_string()), Some(Arc::new(SkillChannel)));
        }
        let mut keys: [Option<SettingKey>; 4] = [None; 4];
        if let Ok(k) = r.register_setting(
            SettingSpec::range(SET_CHAIN_CD, "scythe.setting.chain_cooldown", 0.0, 120.0, 0.5, 12.0)
                .tooltip("scythe.setting.chain_cooldown.tooltip"),
        ) {
            keys[0] = Some(k);
            let _ = r.categorize_setting(SET_CHAIN_CD, CATEGORY_COOLDOWNS);
        }
        if let Ok(k) = r.register_setting(
            SettingSpec::range(SET_SLASH_CD, "scythe.setting.slash_cooldown", 0.0, 60.0, 0.5, 1.0)
                .tooltip("scythe.setting.slash_cooldown.tooltip"),
        ) {
            keys[1] = Some(k);
            let _ = r.categorize_setting(SET_SLASH_CD, CATEGORY_COOLDOWNS);
        }
        if let Ok(k) = r.register_setting(
            SettingSpec::range(SET_WINGS_CD, "scythe.setting.wings_cooldown", 0.0, 120.0, 0.5, 3.0)
                .tooltip("scythe.setting.wings_cooldown.tooltip"),
        ) {
            keys[2] = Some(k);
            let _ = r.categorize_setting(SET_WINGS_CD, CATEGORY_COOLDOWNS);
        }
        if let Ok(k) = r.register_setting(
            SettingSpec::range(SET_SAC_CD, "scythe.setting.sacrificial_cooldown", 0.0, 3600.0, 5.0, 1200.0)
                .tooltip("scythe.setting.sacrificial_cooldown.tooltip"),
        ) {
            keys[3] = Some(k);
            let _ = r.categorize_setting(SET_SAC_CD, CATEGORY_COOLDOWNS);
        }
        let mut state = lock();
        state.set_chain_cd = keys[0];
        state.set_slash_cd = keys[1];
        state.set_wings_cd = keys[2];
        state.set_sac_cd = keys[3];
    }

    /// Melee crits on living targets. Left unchanged for now.
    fn critical_hit(&self, host: HostSide<'_>, event: &mut CriticalHitEvent<'_>) {
        let _ = (host, event);
    }

    /// Right-click with the Withering Scythe: chain the nearest mob in the cone ahead.
    /// Crouch + right-click opens the skill wheel instead. Other equipped skills
    /// run their own cast.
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
                let Some(feet) = me.position(host) else {
                    return Flow::Continue;
                };
                if me.is_crouching(host) == Some(true) {
                    return Flow::Continue;
                }
                let sel = lock()
                    .srv_sel
                    .iter()
                    .rev()
                    .find(|(e, _)| *e == me)
                    .map(|(_, s)| *s)
                    .unwrap_or(SKILL_CHAIN);
                if sel != SKILL_CHAIN {
                    server_skill_cast(server, player, me, look, feet, sel);
                    return Flow::Continue;
                }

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
                let (Some(eye), Some(rot)) = (me.eye_position(host), me.rotation(host)) else {
                    return Flow::Continue;
                };
                let look = look_vector(&rot);
                let Some(feet) = me.position(host) else {
                    return Flow::Continue;
                };
                if me.is_crouching(host) == Some(true) {
                    client.mod_screen_open("scythe");
                    return Flow::Continue;
                }
                let (now0, sel) = {
                    let state = lock();
                    (state.client_now, state.selected)
                };
                if sel != SKILL_CHAIN {
                    client_skill_cast(client, me, look, feet, sel, now0);
                    return Flow::Continue;
                }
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

    /// Each server level tick: tick the skill cooldowns and ritual, tick the
    /// hold lock, and move every held mob (pinned to its lock anchor while
    /// locked, otherwise pulled toward the seal that caught it).
    fn level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent) {
        let _ = event;
        let HostSide::Server(server) = host else {
            return;
        };
        server_skill_tick(server);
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
            let key = state.set_chain_cd;
            let cd = {
                let h: &dyn Host = &*server;
                cd_ticks_from_secs(h, key, COOLDOWN_TICKS)
            };
            state.cooldown_ticks = cd;
        }
    }

    /// The skill wheel screen: dim the world, draw the wheel around the open
    /// book in the middle, highlight the hovered or equipped slice and show
    /// the description panel on the right.
    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if event.screen.mod_screen != Some("scythe") {
            return;
        }
        let [w, h] = event.draw.size();
        let mouse = host.cursor();
        let state = lock();
        let sel = state.selected;
        let now = state.client_now;
        let cd_chain = (state.client_cooldown_until - now).max(0);
        let cdr = state.client_skill_cd;
        let (k_chain, k_slash, k_wings, k_sac) = (
            state.set_chain_cd,
            state.set_slash_cd,
            state.set_wings_cd,
            state.set_sac_cd,
        );
        drop(state);
        let cd = [cd_chain, (cdr[1] - now).max(0), (cdr[2] - now).max(0), 0, (cdr[4] - now).max(0)];
        let host_ref: &dyn Host = host;
        let cd_text = [
            fmt_secs(cd_secs(host_ref, k_chain, 12.0)),
            fmt_secs(cd_secs(host_ref, k_slash, 1.0)),
            fmt_secs(cd_secs(host_ref, k_wings, 3.0)),
            "-".to_string(),
            fmt_secs(cd_secs(host_ref, k_sac, 1200.0)),
        ];
        draw_wheel(event.draw, w, h, mouse, sel, cd, &cd_text);
    }

    /// Clicking a slice of the wheel equips it, tells the server and closes the screen.
    fn screen_mouse_button_pressed_pre(
        &self,
        host: &mut dyn ClientHost,
        event: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if event.screen.mod_screen != Some("scythe") {
            return Flow::Continue;
        }
        if event.button != 0 {
            return Flow::Cancel;
        }
        let w = event.screen.rect[2].max(1.0);
        let h = event.screen.rect[3].max(1.0);
        if let Some(idx) = wheel_hit(w, h, event.screen.mouse) {
            {
                let mut state = lock();
                state.selected = idx as u8;
            }
            let _ = host.send_payload_to_server(
                &PayloadId(CHANNEL.to_string()),
                PayloadBytes(vec![idx as u8]),
            );
            host.mod_screen_close("scythe");
            return Flow::Cancel;
        }
        Flow::Continue
    }

    /// Sacrificial sky: near-black purple, flashing purple on the lightning beat.
    fn compute_fog_color(&self, _host: &dyn ClientHost, event: &mut ComputeFogColorEvent<'_>) {
        let state = lock();
        let Some(rf) = &state.ritual_fx else {
            return;
        };
        let age = state.client_now - rf.start_time;
        if age > RITUAL_FX_TICKS {
            return;
        }
        let flash = if (state.client_now % 47) < 4 { 1.0f32 } else { 0.0 };
        let t = ((age as f32) / RITUAL_GROW_TICKS as f32).clamp(0.0, 1.0).max(0.2);
        event.rgb[0] = (0.05 + 0.45 * flash) * t;
        event.rgb[1] = (0.01 + 0.20 * flash) * t;
        event.rgb[2] = (0.08 + 0.65 * flash) * t;
    }

    /// Sacrificial fog: thick, close, and tinted black-purple.
    fn render_fog(&self, _host: &dyn ClientHost, event: &mut RenderFogEvent<'_>) {
        let state = lock();
        let Some(rf) = &state.ritual_fx else {
            return;
        };
        if state.client_now - rf.start_time > RITUAL_FX_TICKS {
            return;
        }
        let fog = &mut *event.fog;
        fog.environmental_end = fog.environmental_end.min(48.0);
        fog.render_distance_end = fog.render_distance_end.min(96.0);
        fog.sky_end = fog.sky_end.min(96.0);
        fog.color[0] = 0.07;
        fog.color[1] = 0.015;
        fog.color[2] = 0.10;
    }

    /// Each client frame: draw every live seal portal, its chain links and the
    /// skill visuals (Death Slash, wings, Sacrificial).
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
                let key = state.set_chain_cd;
                let cd = cd_ticks_from_secs(h, key, COOLDOWN_TICKS);
                state.client_cooldown_until = game_time + cd;
            }
            if let Some(lk) = state.client_lock {
                if game_time > lk.until {
                    state.client_lock = None;
                }
            }
        }

        let mut lines: Vec<WorldLine> = Vec::with_capacity(640 * draws.len() + 256);
        let mut quads: Vec<WorldQuad> = Vec::with_capacity(32 * draws.len() + 64);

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

        // 3. Skill visuals: Death Slash, Death Angel Wings, Sacrificial.
        {
            let mut state = lock();
            let now = game_time;
            state.slashes.retain(|s| now - s.start_time < SLASH_LIFE_TICKS);
            let slashes: Vec<(f64, [f64; 3], [f64; 3])> = state
                .slashes
                .iter()
                .map(|s| ((now - s.start_time) as f64, s.origin, s.dir))
                .collect();
            for (age, origin, dir) in slashes {
                let t = (age / SLASH_LIFE_TICKS as f64).clamp(0.0, 1.0);
                push_slash(&mut lines, &mut quads, origin, dir, t, 1.0 - t * t);
            }
            let wings_folded = state
                .wings
                .as_ref()
                .and_then(|w| w.fold_time)
                .map_or(false, |ft| now - ft >= WINGS_FOLD_TICKS);
            if wings_folded {
                state.wings = None;
            }
            if let Some(w) = state.wings.as_ref() {
                let age = (now - w.start_time) as f64;
                // Horizontal body facing only: pitch is ignored so the wings stay
                // flat on the back instead of swinging through the body.
                let forward = match owner.rotation(h) {
                    Some(r) => {
                        let (sy, cy) = r[0].to_radians().sin_cos();
                        [-sy as f64, 0.0, cy as f64]
                    }
                    None => [0.0, 0.0, 1.0],
                };
                let flying = host
                    .local_player()
                    .and_then(|p| p.abilities(h))
                    .map_or(false, |a| a.flying);
                let fold = w
                    .fold_time
                    .map(|ft| ((now - ft) as f64 / WINGS_FOLD_TICKS as f64).clamp(0.0, 1.0))
                    .unwrap_or(0.0);
                if let Some(pos) = owner.position(h) {
                    push_wings(&mut lines, &mut quads, pos, forward, age, flying, now as f64, fold);
                }
            }
            let rf_opt = state.ritual_fx.take();
            if let Some(rf) = rf_opt {
                let age = now - rf.start_time;
                if age <= RITUAL_FX_TICKS {
                    let agef = age as f64;
                    let nowf = now as f64;
                    let c = [rf.center[0], rf.center[1] + 0.05, rf.center[2]];
                    // Circle: grows 0 -> 50 blocks over the first 5 s, holds,
                    // then shrinks and fades away over the last 2 s after the
                    // pillars have sunk back down.
                    let grow = (agef / RITUAL_GROW_TICKS as f64).min(1.0);
                    let shrink_start = (RITUAL_KILL_TICK + RITUAL_PILLAR_SINK_TICKS) as f64;
                    let shrink = ((agef - shrink_start) / RITUAL_SHRINK_TICKS as f64).clamp(0.0, 1.0);
                    let radius = RITUAL_RADIUS * grow * (1.0 - shrink);
                    let alpha = if shrink > 0.0 {
                        (1.0 - shrink).clamp(0.0, 1.0)
                    } else {
                        (agef / 10.0).clamp(0.0, 1.0)
                    };
                    if radius > 0.25 {
                        push_ritual_circle(&mut lines, c, radius, alpha, nowf);
                        push_ritual_haze(&mut quads, c, radius, alpha, nowf, eye);
                    }
                    // Pillars: rise out of a ground portal at their points over
                    // the first 4 s, hold until the kill, then sink back down
                    // over 2 s.
                    let rise = (agef / RITUAL_PILLAR_RISE_TICKS as f64).clamp(0.0, 1.0);
                    let sink = ((agef - RITUAL_KILL_TICK as f64) / RITUAL_PILLAR_SINK_TICKS as f64).clamp(0.0, 1.0);
                    let pillar_t = (rise * (1.0 - sink)).clamp(0.0, 1.0);
                    if pillar_t > 0.01 {
                        let pillar_h = 18.0 * pillar_t;
                        let portal_alpha = alpha * (1.0 - pillar_t);
                        for k in 0..3 {
                            let a = TAU * k as f64 / 3.0 + 1.0;
                            let base = [
                                c[0] + RITUAL_RADIUS * 0.78 * a.cos(),
                                c[1],
                                c[2] + RITUAL_RADIUS * 0.78 * a.sin(),
                            ];
                            if portal_alpha > 0.01 {
                                push_ring(
                                    &mut lines,
                                    [base[0], base[1] + 0.03, base[2]],
                                    [1.0, 0.0, 0.0],
                                    [0.0, 0.0, 1.0],
                                    1.7 + 1.9 * pillar_t,
                                    20,
                                    with_alpha(COLOR_PILLAR_GLOW, portal_alpha),
                                    2.6,
                                );
                                push_ring(
                                    &mut lines,
                                    [base[0], base[1] + 0.03, base[2]],
                                    [1.0, 0.0, 0.0],
                                    [0.0, 0.0, 1.0],
                                    1.0 + 1.2 * pillar_t,
                                    16,
                                    with_alpha(COLOR_SEAL, portal_alpha * 0.8),
                                    2.0,
                                );
                            }
                            push_pillar(&mut lines, &mut quads, base, pillar_h, 2.6, alpha, nowf);
                            push_pillar_haze(&mut quads, base, pillar_h, alpha, nowf, eye, k);
                        }
                    }
                    // Chains: only after the circle is full, and only on mobs
                    // inside the circle. A seal opens 30 blocks above each mob,
                    // the chain shoots down in a curve, straightens on attach
                    // and pin the mob, the soul is lifted slowly up the chain
                    // over 5 s, and the chain retracts back into the seal.
                    let chain_spawn = RITUAL_CHAIN_SPAWN_TICK as f64;
                    let extend = RITUAL_CHAIN_EXTEND_TICKS as f64;
                    let lift_start = RITUAL_LIFT_START as f64;
                    let retract_start = RITUAL_CHAIN_RETRACT_TICK as f64;
                    let retract = RITUAL_CHAIN_RETRACT_TICKS as f64;
                    let kill_tick = RITUAL_KILL_TICK as f64;
                    if agef >= chain_spawn && agef < kill_tick {
                        let chain_age = agef - chain_spawn;
                        let seal_open = (chain_age / 10.0).min(1.0);
                        let seal_close = ((agef - retract_start) / retract).clamp(0.0, 1.0);
                        for &t in &rf.targets {
                            if t.is_alive(h) != Some(true) {
                                continue;
                            }
                            let Some(tp) = t.position(h) else {
                                continue;
                            };
                            let dx = tp[0] - rf.center[0];
                            let dz = tp[2] - rf.center[2];
                            if dx * dx + dz * dz > RITUAL_RADIUS * RITUAL_RADIUS {
                                continue;
                            }
                            let chest = [tp[0], tp[1] + 1.0, tp[2]];
                            let seal = [tp[0], tp[1] + RITUAL_CHAIN_HEIGHT, tp[2]];
                            let seal_scale = seal_open * (1.0 - seal_close);
                            if seal_scale > 0.01 {
                                push_drop_seal(&mut lines, &mut quads, seal, 1.1 * seal_scale, nowf * 0.05, alpha * seal_scale, nowf);
                                push_billboard(&mut quads, seal, eye, 2.2 * seal_scale, 2.2 * seal_scale, with_alpha(COLOR_SEAL_DIM, alpha * 0.14 * seal_scale));
                            }
                            if chain_age < extend {
                                let t01 = (chain_age / extend).clamp(0.0, 1.0);
                                let bend = chain_bend(seal, chest, 1.0 - t01 * t01);
                                push_chain_curve(&mut lines, seal, chest, bend, t01.max(0.10), COLOR_CHAIN, 3.0);
                            } else if agef < retract_start {
                                push_chain_curve(&mut lines, seal, chest, [0.0, 0.0, 0.0], 1.0, COLOR_CHAIN, 3.0);
                            } else {
                                let r01 = ((agef - retract_start) / retract).clamp(0.0, 1.0);
                                let end = [
                                    chest[0] + (seal[0] - chest[0]) * r01,
                                    chest[1] + (seal[1] - chest[1]) * r01,
                                    chest[2] + (seal[2] - chest[2]) * r01,
                                ];
                                push_chain_curve(&mut lines, seal, end, [0.0, 0.0, 0.0], 1.0, COLOR_CHAIN, 3.0);
                            }
                            if agef >= lift_start {
                                let lift = ((agef - lift_start) / (kill_tick - lift_start)).clamp(0.0, 1.0);
                                let soul = [
                                    chest[0] + (seal[0] - chest[0]) * lift,
                                    chest[1] + (seal[1] - chest[1]) * lift,
                                    chest[2] + (seal[2] - chest[2]) * lift,
                                ];
                                let to_eye = normalize([
                                    eye[0] - soul[0],
                                    eye[1] - soul[1],
                                    eye[2] - soul[2],
                                ]);
                                let su = normalize(cross([0.0, 1.0, 0.0], to_eye));
                                push_plane_quad(&mut quads, soul, su, [0.0, 1.0, 0.0], 0.30, with_alpha(COLOR_SOUL, alpha * 0.9));
                                push_billboard(&mut quads, soul, eye, 0.55, 0.75, with_alpha(COLOR_SEAL, alpha * 0.20));
                            }
                        }
                    }
                    state.ritual_fx = Some(rf);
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
