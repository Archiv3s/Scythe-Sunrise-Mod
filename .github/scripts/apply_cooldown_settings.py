#!/usr/bin/env python3
"""Add editable cooldown settings to the Scythe mod (Options > Mods).

Run from the repository root. Idempotent: exits 0 without changes once the
settings are in src/lib.rs.
"""
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
LIB = ROOT / "src" / "lib.rs"
LANG = ROOT / "assets" / "scythe" / "lang" / "en_us.json"
README = ROOT / "README.md"

text = LIB.read_text(encoding="utf-8")
if "SET_CHAIN_CD" in text:
    print("cooldown settings already applied")
    sys.exit(0)


def sub(old, new):
    global text
    n = text.count(old)
    if n != 1:
        print("anchor matched %d times (expected 1): %r" % (n, old[:90]))
        sys.exit(1)
    text = text.replace(old, new, 1)


# 1. Imports: SettingKey, SettingSpec.
sub(
"""    SoundSource, SubmitCustomGeometryEvent,""",
"""    SettingKey, SettingSpec, SoundSource, SubmitCustomGeometryEvent,""",
)

# 2. Setting key constants.
sub(
"""/// How close a locked mob is pinned to its lock anchor, in blocks.
const LOCK_ANCHOR_STOP: f64 = 0.35;
""",
"""/// How close a locked mob is pinned to its lock anchor, in blocks.
const LOCK_ANCHOR_STOP: f64 = 0.35;
/// Setting keys for the editable cooldowns (Options > Mods, in seconds, for testing).
const SET_CHAIN_CD: &str = "chain_cooldown";
const SET_SLASH_CD: &str = "slash_cooldown";
const SET_WINGS_CD: &str = "wings_cooldown";
const SET_SAC_CD: &str = "sacrificial_cooldown";
const CATEGORY_COOLDOWNS: &str = "scythe.category.cooldowns";
""",
)

# 3. The wheel's COOLDOWN line reads the settings; drop the static text.
sub(
"""const SKILL_CD_TEXT: [&str; SKILL_COUNT] = ["12s", "1s", "3s", "-", "20m"];
""",
"",
)

sub(
"""        "then kill them instantly.",
        "Cooldown: 20 minutes",
    ],
""",
"""        "then kill them instantly.",
    ],
""",
)

# 4. State fields.
sub(
"""    /// Live Sacrificial on the server.
    ritual: Option<Ritual>,
}
""",
"""    /// Live Sacrificial on the server.
    ritual: Option<Ritual>,
    /// Setting handles for the editable cooldowns (seconds), filled at registration.
    set_chain_cd: Option<SettingKey>,
    set_slash_cd: Option<SettingKey>,
    set_wings_cd: Option<SettingKey>,
    set_sac_cd: Option<SettingKey>,
}
""",
)

sub(
"""        ritual_fx: None,
        ritual: None,
    }
}
""",
"""        ritual_fx: None,
        ritual: None,
        set_chain_cd: None,
        set_slash_cd: None,
        set_wings_cd: None,
        set_sac_cd: None,
    }
}
""",
)

# 5. Cooldown helpers.
sub(
"""fn lock() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}
""",
"""fn lock() -> std::sync::MutexGuard<'static, State> {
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
""",
)

# 6. Register the settings in Hooks::register.
sub(
"""    /// Registers the raw skill channel the wheel sends on.
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        let mut reg = r.payload_handlers();
        let mut pr = reg.registrar("1");
        pr.play_raw(PayloadId(CHANNEL.to_string()), Some(Arc::new(SkillChannel)));
    }
""",
"""    /// Registers the raw skill channel the wheel sends on and the editable cooldown settings.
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
""",
)

# 7. Server skill casts use the setting.
sub(
"""    {
        let state = lock();
        if state.skill_cd[idx] > 0 {
            return;
        }
    }
    match sel {
""",
"""    {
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
""",
)
sub("""            lock().skill_cd[idx] = SLASH_CD_TICKS;
""", """            lock().skill_cd[idx] = cd;
""")
sub("""                lock().skill_cd[idx] = WINGS_CD_TICKS;
""", """                lock().skill_cd[idx] = cd;
""")
sub("""            state.skill_cd[idx] = SAC_CD_TICKS;
""", """            state.skill_cd[idx] = cd;
""")

# 8. Client skill casts use the setting.
sub(
"""    {
        let state = lock();
        if state.client_skill_cd[idx] > now {
            return;
        }
    }
    match sel {
""",
"""    {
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
""",
)
sub("""            state.client_skill_cd[idx] = now + SLASH_CD_TICKS;
""", """            state.client_skill_cd[idx] = now + cd;
""")
sub("""            state.client_skill_cd[idx] = now + WINGS_CD_TICKS;
""", """            state.client_skill_cd[idx] = now + cd;
""")
sub("""            state.client_skill_cd[idx] = now + SAC_CD_TICKS;
""", """            state.client_skill_cd[idx] = now + cd;
""")

# 9. Wheel shows the current cooldown values.
sub(
"""    sel: u8,
    cd: [i64; SKILL_COUNT],
) {
""",
"""    sel: u8,
    cd: [i64; SKILL_COUNT],
    cd_text: &[String; SKILL_COUNT],
) {
""",
)
sub(
"""    let cd_line = format!("COOLDOWN: {}", SKILL_CD_TEXT[show]);
""",
"""    let cd_line = format!("COOLDOWN: {}", cd_text[show]);
""",
)
sub(
"""        let state = lock();
        let sel = state.selected;
        let now = state.client_now;
        let cd_chain = (state.client_cooldown_until - now).max(0);
        let cdr = state.client_skill_cd;
        drop(state);
        let cd = [cd_chain, (cdr[1] - now).max(0), (cdr[2] - now).max(0), 0, (cdr[4] - now).max(0)];
        draw_wheel(event.draw, w, h, mouse, sel, cd);
""",
"""        let state = lock();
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
""",
)

# 10. Chain cooldown (server) reads the setting when it starts.
sub(
"""        // Cooldown starts once the last seal of the sequence has closed.
        if had_pulls && state.pulls.is_empty() && state.cooldown_ticks <= 0 {
            state.cooldown_ticks = COOLDOWN_TICKS;
        }
""",
"""        // Cooldown starts once the last seal of the sequence has closed.
        if had_pulls && state.pulls.is_empty() && state.cooldown_ticks <= 0 {
            let key = state.set_chain_cd;
            let cd = {
                let h: &dyn Host = &*server;
                cd_ticks_from_secs(h, key, COOLDOWN_TICKS)
            };
            state.cooldown_ticks = cd;
        }
""",
)

# 11. Chain cooldown (client) reads the setting when it starts.
sub(
"""            // Cooldown starts once every seal of the sequence has finished closing.
            if had_fx && state.fx.is_empty() {
                state.client_cooldown_until = game_time + COOLDOWN_TICKS;
            }
""",
"""            // Cooldown starts once every seal of the sequence has finished closing.
            if had_fx && state.fx.is_empty() {
                let key = state.set_chain_cd;
                let cd = cd_ticks_from_secs(h, key, COOLDOWN_TICKS);
                state.client_cooldown_until = game_time + cd;
            }
""",
)

LIB.write_text(text, encoding="utf-8")

lang = json.loads(LANG.read_text(encoding="utf-8"))
lang.update({
    "scythe.category.cooldowns": "Cooldowns (testing)",
    "scythe.setting.chain_cooldown": "Chain cooldown (seconds)",
    "scythe.setting.chain_cooldown.tooltip": "Cooldown after a chain seal sequence closes. Default 12.",
    "scythe.setting.slash_cooldown": "Death Slash cooldown (seconds)",
    "scythe.setting.slash_cooldown.tooltip": "Cooldown after Death Slash. Default 1.",
    "scythe.setting.wings_cooldown": "Death Angel Wings cooldown (seconds)",
    "scythe.setting.wings_cooldown.tooltip": "Cooldown after toggling the wings. Default 3.",
    "scythe.setting.sacrificial_cooldown": "Sacrificial cooldown (seconds)",
    "scythe.setting.sacrificial_cooldown.tooltip": "Cooldown after Sacrificial. Default 1200 (20 minutes).",
})
LANG.write_text(json.dumps(lang, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")

readme = README.read_text(encoding="utf-8")
if "## Settings (Options > Mods" not in readme:
    readme = readme.rstrip("\n") + "\n\n" + (
        "## Settings (Options > Mods -> Scythe -> Config)\n\n"
        "All skill cooldowns are editable in seconds for testing, under one \"Cooldowns (testing)\" heading:\n\n"
        "- **Chain cooldown:** 0 to 120 s, step 0.5, default 12 s. Starts when the last seal of a sequence closes.\n"
        "- **Death Slash cooldown:** 0 to 60 s, step 0.5, default 1 s.\n"
        "- **Death Angel Wings cooldown:** 0 to 120 s, step 0.5, default 3 s.\n"
        "- **Sacrificial cooldown:** 0 to 3600 s, step 5, default 1200 s (20 minutes).\n\n"
        "0 means the skill can be used again immediately. Slash, wings and Sacrificial read the setting when cast; the chain cooldown reads it when the cooldown starts. The wheel's COOLDOWN line shows the current values.\n"
    )
    README.write_text(readme, encoding="utf-8")

print("cooldown settings applied")
