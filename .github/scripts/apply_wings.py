"""Patch src/lib.rs: golden feathered wings pinned to the back + fold-in on recast."""
import pathlib

p = pathlib.Path("src/lib.rs")
s = p.read_text()


def sub(old, new):
    global s
    n = s.count(old)
    assert n == 1, f"expected 1 match, got {n}: {old[:70]!r}"
    s = s.replace(old, new)


def sub_range(start, end, new):
    global s
    i = s.index(start)
    j = s.index(end, i)
    s = s[:i] + new + s[j:]


sub(
    "const COLOR_WING: u32 = 0xE80B_0B14;\n"
    "const COLOR_WING_EDGE: u32 = 0xFF3A_2C5A;\n",
    "const COLOR_WING: u32 = 0xE8FFF1CC;\n"
    "const COLOR_WING_EDGE: u32 = 0xFFFFD978;\n"
    "const COLOR_WING_GLOW: u32 = 0x40FFE49A;\n"
    "/// Ticks the wings take to fold back into the body when cast again.\n"
    "const WINGS_FOLD_TICKS: i64 = 10;\n",
)

sub(
    "struct WingsFx {\n"
    "    start_time: i64,\n"
    "}\n",
    "struct WingsFx {\n"
    "    start_time: i64,\n"
    "    /// When the second cast started pulling the wings back in.\n"
    "    fold_time: Option<i64>,\n"
    "}\n",
)

sub(
    "            if state.wings.is_some() {\n"
    "                state.wings = None;\n"
    "            } else {\n"
    "                state.wings = Some(WingsFx { start_time: now });\n"
    "            }\n",
    "            let folding = state.wings.as_ref().map_or(false, |w| w.fold_time.is_some());\n"
    "            if state.wings.is_some() && !folding {\n"
    "                if let Some(ref mut w) = state.wings {\n"
    "                    w.fold_time = Some(now);\n"
    "                }\n"
    "            } else {\n"
    "                state.wings = Some(WingsFx { start_time: now, fold_time: None });\n"
    "            }\n",
)

sub(
    '        "Death Angel Wings. Four black wings",\n'
    '        "sprout from your back and let you fly.",\n'
    '        "They spread out when cast and flap",\n'
    '        "while you are flying.",\n'
    '        "Cast again to fold them away.",\n',
    '        "Death Angel Wings. Golden feathered",\n'
    '        "wings spread from your back and let",\n'
    '        "you fly. They stay anchored to your",\n'
    '        "back and flap while you are flying.",\n'
    '        "Cast again to pull them back in.",\n',
)

render_new = '''            let wings_folded = state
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
'''
sub_range(
    "            if let Some(ref w) = state.wings {",
    "            let rf_opt = state.ritual_fx.take();",
    render_new,
)

wings_new = '''fn push_wings(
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
    let spread = ((age / 10.0).min(1.0)) * (1.0 - fold.clamp(0.0, 1.0));
    if spread <= 0.01 {
        return;
    }
    let alpha = (0.95 * (1.0 - fold * fold)).clamp(0.0, 1.0);
    let back = [feet[0] - f[0] * 0.24, feet[1] + 1.22, feet[2] - f[2] * 0.24];
    let flap_ang = if flying {
        (time * 0.45).sin() * 0.55
    } else {
        (time * 0.08).sin() * 0.10
    };
    let (sf, cf) = flap_ang.sin_cos();
    for &s in &[-1.0f64, 1.0] {
        let rs = scale(right, s);
        // Wing-plane basis: oc = outward, uc = up, both rolled around the
        // forward axis by the flap so both wings rise and fall together.
        let oc = add(scale(rs, cf), scale(up, sf));
        let uc = add(scale(up, cf), scale(rs, -sf));
        let pt = |a: f64, b: f64, d: f64| -> [f64; 3] {
            [
                back[0] + (oc[0] * a + uc[0] * b) * spread - f[0] * d * spread,
                back[1] + (oc[1] * a + uc[1] * b) * spread - f[1] * d * spread,
                back[2] + (oc[2] * a + uc[2] * b) * spread - f[2] * d * spread,
            ]
        };
        // Arm curve in wing-local coordinates (a outward, b up): root -> wrist -> tip.
        let root = [0.06f64, 0.05f64];
        let wrist = [0.82f64, 0.98f64];
        let tipc = [1.90f64, 0.72f64];
        let bez = |t: f64| -> [f64; 2] {
            let u = 1.0 - t;
            [
                u * u * root[0] + 2.0 * u * t * wrist[0] + t * t * tipc[0],
                u * u * root[1] + 2.0 * u * t * wrist[1] + t * t * tipc[1],
            ]
        };
        // Soft golden glow sheet behind the feathers.
        quads.push(WorldQuad::new(
            [
                pt(0.05, 0.10, 0.02),
                pt(0.95, 1.08, 0.05),
                pt(2.25, 0.20, 0.10),
                pt(0.95, -0.70, 0.05),
            ],
            with_alpha(COLOR_WING_GLOW, alpha * 0.55),
            WorldDepth::Tested,
        ));
        // Arm bone.
        let mut prev = pt(root[0], root[1], 0.02);
        for k in 1..=8 {
            let t = k as f64 / 8.0;
            let p2 = bez(t);
            let cur = pt(p2[0], p2[1], 0.02 + 0.08 * t);
            lines.push(WorldLine::new(
                prev,
                cur,
                with_alpha(COLOR_WING_EDGE, alpha),
                3.0,
                WorldDepth::Tested,
            ));
            prev = cur;
        }
        // Feathers fanning off the arm: short near the shoulder, long at the tip.
        let count = 10usize;
        for i in 0..count {
            let t = (i as f64 + 0.5) / count as f64;
            let p2 = bez(t);
            let theta = -0.10 + 1.25 * t;
            let (st, ct) = theta.sin_cos();
            let (da, db) = (st, -ct);
            let (sa, sb) = (ct, st);
            let len = 0.55 + 1.05 * t.powf(1.3);
            let w = 0.13;
            let d0 = 0.05 + 0.10 * t;
            quads.push(WorldQuad::new(
                [
                    pt(p2[0] - sa * w, p2[1] - sb * w, d0),
                    pt(p2[0] + sa * w, p2[1] + sb * w, d0),
                    pt(p2[0] + da * len + sa * w * 0.35, p2[1] + db * len + sb * w * 0.35, d0),
                    pt(p2[0] + da * len - sa * w * 0.35, p2[1] + db * len - sb * w * 0.35, d0),
                ],
                with_alpha(COLOR_WING, alpha),
                WorldDepth::Tested,
            ));
            lines.push(WorldLine::new(
                pt(p2[0], p2[1], d0),
                pt(p2[0] + da * len, p2[1] + db * len, d0),
                with_alpha(COLOR_WING_EDGE, alpha * 0.9),
                1.6,
                WorldDepth::Tested,
            ));
        }
    }
}
'''
sub_range(
    "fn push_wings(",
    "\nfn push_ritual_circle(",
    wings_new,
)

p.write_text(s)

readme = pathlib.Path("README.md")
r = readme.read_text()
if "WINGS_FOLD_TICKS" not in r:
    r += "\n## Death Angel Wings (rework)\n"
    r += "\n- Golden feathered wings: each wing is ten feather quads fanning off a curved arm bone (root -> wrist -> tip), with a gold arm line, gold shaft lines and a soft golden glow sheet behind them. Colours: `COLOR_WING` (ivory-gold fill), `COLOR_WING_EDGE` (gold lines), `COLOR_WING_GLOW` (low-alpha gold glow).\n"
    r += "- Wings are anchored on the back from the body's horizontal facing (yaw only). Pitch is ignored, so looking up or down no longer swings the wings through the body.\n"
    r += "- First cast spreads them from the back over 10 ticks; while flying they flap, standing still they sway gently.\n"
    r += "- Casting again starts a fold: over `WINGS_FOLD_TICKS` (10 ticks, 0.5 s) they shrink and fade back into the back, then are removed. Casting while a fold is running starts a fresh spread.\n"
    readme.write_text(r)

print("wings patch applied")
