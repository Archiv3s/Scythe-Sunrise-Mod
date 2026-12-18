#!/usr/bin/env python3
"""Sacrificial timing rework: pillars rise 4s, circle grows 5s, chains spawn
after the circle is full (only on mobs inside the circle), chains pin and
retract, souls lift 5s, kill after retract, pillars sink, circle shrinks.
Idempotent."""
import pathlib
import sys

p = pathlib.Path("src/lib.rs")
s = p.read_text(encoding="utf-8")

if "RITUAL_PILLAR_RISE_TICKS" in s:
    print("sacrificial timing already applied")
    sys.exit(0)

# 1. Constants.
old_const = '''/// Ticks the Sacrificial circle takes to grow to full size.
const RITUAL_GROW_TICKS: i64 = 160;
/// Ritual tick at which the mobs start lifting.
const RITUAL_LIFT_START: i32 = 40;
/// Ritual tick at which the lifted mobs die.
const RITUAL_KILL_TICK: i32 = 200;
/// How long the Sacrificial visuals last, in ticks.
const RITUAL_FX_TICKS: i64 = 240;
'''
new_const = '''/// Ticks the Sacrificial pillars take to rise from the ground portal (4 s).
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
'''
if s.count(old_const) != 1:
    print("constants anchor count %d" % s.count(old_const))
    sys.exit(1)
s = s.replace(old_const, new_const)

# 2. inside_circle helper before the server skill casts section.
anchor = "// --- server skill casts ---"
if s.count(anchor) != 1:
    print("server casts anchor count %d" % s.count(anchor))
    sys.exit(1)
helper = '''/// Whether `pos` is inside the Sacrificial circle on the ground (horizontal
/// distance from `center` within `radius`).
fn inside_circle(center: [f64; 3], pos: [f64; 3], radius: f64) -> bool {
    let dx = pos[0] - center[0];
    let dz = pos[2] - center[2];
    dx * dx + dz * dz <= radius * radius
}

'''
s = s.replace(anchor, helper + anchor, 1)

# 3. Skill wheel description.
old_desc = '''    &[
        "Sacrificial. A purple-black hexagram",
        "circle opens under your feet and grows",
        "to 50 blocks. Three black-purple",
        "pillars rise at its points, black-purple",
        "fog and a black sky with purple",
        "lightning take over. Chains drop 30",
        "blocks above every mob within 120",
        "blocks, lift them slowly by the soul,",
        "then kill them instantly.",
    ],
'''
new_desc = '''    &[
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
'''
if s.count(old_desc) != 1:
    print("desc anchor count %d" % s.count(old_desc))
    sys.exit(1)
s = s.replace(old_desc, new_desc)

# 4. Server ritual tick.
start = s.index("    r.elapsed += 1;\n    let mut finished = false;")
end_marker = "    if !finished {\n        lock().ritual = Some(r);\n    }\n}"
end = s.index(end_marker, start) + len(end_marker)
new_server = '''    r.elapsed += 1;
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
}'''
s = s[:start] + new_server + s[end:]

# 5. Client ritual draw block.
start = s.index("            let rf_opt = state.ritual_fx.take();")
end_marker = "                    state.ritual_fx = Some(rf);\n                }\n            }"
end = s.index(end_marker, start) + len(end_marker)
new_client = '''            let rf_opt = state.ritual_fx.take();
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
            }'''
s = s[:start] + new_client + s[end:]

p.write_text(s, encoding="utf-8")
print("sacrificial timing applied")
