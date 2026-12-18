#!/usr/bin/env python3
"""Rework the wings (solid layered golden wings rooted on the back) and the
Sacrificial skill (client target list so the chains actually spawn, haze,
better pillars). Run from the repository root. Idempotent."""
import pathlib
import sys

LIB = pathlib.Path("src/lib.rs")
text = LIB.read_text(encoding="utf-8")

if "WING_LAYER_V2" in text:
    print("skill v2 already applied")
    sys.exit(0)


def sub(old, new):
    global text
    n = text.count(old)
    if n != 1:
        print("anchor matched %d times (expected 1): %r" % (n, old[:90]))
        sys.exit(1)
    text = text.replace(old, new, 1)


def span(start, end, new):
    global text
    i = text.find(start)
    if i < 0:
        print("span start missing: %r" % start[:90])
        sys.exit(1)
    j = text.find(end, i + len(start))
    if j < 0:
        print("span end missing: %r" % end[:90])
        sys.exit(1)
    text = text[:i] + new + text[j:]


# 1. New colours.
sub(
    "const COLOR_SOUL: u32 = 0xFFE9_D5FF;\n",
    "const COLOR_SOUL: u32 = 0xFFE9_D5FF;\n"
    "/// Mid layer of the wing feathers (warm ivory-gold).\n"
    "const COLOR_WING_MID: u32 = 0xF4FFE7A8;\n"
    "/// Small covert feathers near the arm (brightest gold).\n"
    "const COLOR_WING_COVERT: u32 = 0xF8FFF6D6;\n"
    "/// Sacrificial haze: near-black violet and its lighter glow.\n"
    "const COLOR_HAZE: u32 = 0xFF1A0B26;\n"
    "const COLOR_HAZE_LIGHT: u32 = 0xFF7A3FB8;\n"
    "/// Lit face of the Sacrificial pillars.\n"
    "const COLOR_PILLAR_LIT: u32 = 0xE02A1550;\n",
)

WINGS_NEW = r'''/// One feather: a pointed quad from `base` along `dir` for `len` blocks with a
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

'''
span("fn push_wings(", "fn push_ritual_circle(", WINGS_NEW)

# 2. Haze rings inside the circle itself.
sub(
    "    push_ring(lines, center, u, v, r * 0.10, 24, with_alpha(COLOR_SEAL_DIM, alpha), 2.0);\n",
    "    push_ring(lines, center, u, v, r * 0.10, 24, with_alpha(COLOR_SEAL_DIM, alpha), 2.0);\n"
    "    // Thick low-alpha bands standing in for the haze bloom on the floor.\n"
    "    push_ring(lines, center, u, v, r * 1.02, 72, with_alpha(COLOR_SEAL_DIM, alpha * 0.16), 16.0);\n"
    "    push_ring(lines, center, u, v, r * 0.70, 64, with_alpha(COLOR_PILLAR_GLOW, alpha * 0.10), 22.0);\n",
)

PILLAR_NEW = r'''/// A tapered black-purple pillar: octagonal fluted shaft with a flared foot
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

'''
span("fn push_pillar(", "/// Living non-player mobs within", PILLAR_NEW)

# 3. Client target list: a client's `living` only answers for the local player,
#    so the old filter skipped every mob and no chains ever spawned.
GATHER_CLIENT = r'''/// Client-side Sacrificial targets: every living tracked mob in range. A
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
        if entity.kind(host).and_then(|k| k.id(host)).map_or(false, |id| id == "minecraft:player") {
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

'''
sub(
    "// --- server skill casts ---\n",
    GATHER_CLIENT + "// --- server skill casts ---\n",
)
sub(
    "                let h: &dyn Host = host;\n                gather_mobs(h, me, feet, RITUAL_RANGE)\n",
    "                let h: &dyn Host = host;\n                gather_mobs_client(h, me, feet, RITUAL_RANGE)\n",
)

RITUAL_RENDER = r'''            let rf_opt = state.ritual_fx.take();
            if let Some(rf) = rf_opt {
                let age = now - rf.start_time;
                if age <= RITUAL_FX_TICKS {
                    let agef = age as f64;
                    let radius = RITUAL_RADIUS * (agef / RITUAL_GROW_TICKS as f64).min(1.0);
                    let fade = 1.0 - agef / RITUAL_FX_TICKS as f64;
                    let alpha = (fade / 0.15).clamp(0.0, 1.0);
                    let c = [rf.center[0], rf.center[1] + 0.05, rf.center[2]];
                    if radius > 0.5 {
                        push_ritual_circle(&mut lines, c, radius, alpha, now as f64);
                        push_ritual_haze(&mut quads, c, radius, alpha, now as f64, eye);
                        for k in 0..3 {
                            let a = TAU * k as f64 / 3.0 + 1.0;
                            let base = [
                                c[0] + radius * 0.78 * a.cos(),
                                c[1],
                                c[2] + radius * 0.78 * a.sin(),
                            ];
                            push_pillar(&mut lines, &mut quads, base, 18.0, 2.6, alpha, now as f64);
                            push_pillar_haze(&mut quads, base, 18.0, alpha, now as f64, eye, k);
                        }
                    }
                    // Chains: a seal opens 30 blocks above each enemy, a chain
                    // drops from it to the mob's chest, and its soul lifts off.
                    for &t in &rf.targets {
                        if t.is_alive(h) != Some(true) {
                            continue;
                        }
                        let Some(tp) = t.position(h) else {
                            continue;
                        };
                        let chest = [tp[0], tp[1] + 1.0, tp[2]];
                        let seal = [tp[0], tp[1] + RITUAL_CHAIN_HEIGHT, tp[2]];
                        push_drop_seal(&mut lines, &mut quads, seal, 1.1, now as f64 * 0.05, alpha, now as f64);
                        push_billboard(&mut quads, seal, eye, 2.2, 2.2, with_alpha(COLOR_SEAL_DIM, alpha * 0.14));
                        push_chain_curve(&mut lines, seal, chest, [0.0, 0.0, 0.0], 1.0, COLOR_CHAIN, 3.0);
                        let lift = ((agef - RITUAL_LIFT_START as f64) / 40.0).clamp(0.0, 6.0);
                        let soul = [chest[0], chest[1] + lift, chest[2]];
                        let to_eye = normalize([
                            eye[0] - soul[0],
                            eye[1] - soul[1],
                            eye[2] - soul[2],
                        ]);
                        let su = normalize(cross([0.0, 1.0, 0.0], to_eye));
                        push_plane_quad(&mut quads, soul, su, [0.0, 1.0, 0.0], 0.30, with_alpha(COLOR_SOUL, alpha * 0.9));
                        push_billboard(&mut quads, soul, eye, 0.55, 0.75, with_alpha(COLOR_SEAL, alpha * 0.20));
                    }
                    state.ritual_fx = Some(rf);
                }
            }
        }'''
span("            let rf_opt = state.ritual_fx.take();", "\n        if !lines.is_empty() {", RITUAL_RENDER)

LIB.write_text(text, encoding="utf-8")
print("skill v2 applied: %d bytes" % len(text))
