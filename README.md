# Scythe (Sunrise native mod)

Draft port of the scythe to Sunrise native format. **Not compiled, not run in game.**

## What is in the repo
- `sunrise-mod.toml`, pinned to Sunrise SDK `814d486`.
- `src/lib.rs`: a `critical_hit` handler with the signature from the pinned SDK. It does nothing yet.
- `assets/scythe/sounds.json`: names two sounds, `scythe:fire` and `scythe:lockon`.

## Not done
- **Sound files are missing.** `assets/scythe/sounds/` is empty. The planned sources are `fire.ogg` and `lockon.ogg` from the Orbital Laser mod (MIT, Stink-O, port by Igor). Add them before building.
- **Crit burst and crit cut.** The `critical_hit` hook gets no host handle and no attacker or target id, so these need another hook. `hurt_enemy` (server, gives the stack, entity id and kind) or `attack_entity` (server, gives entity id, kind and position, and can cancel) would need to carry the crit flag across.
- **P-key chain pull.** The SDK has `key_mapping_pre` and `input_key` (both client-side). `key_mapping_pre` names gameplay mappings such as `key.attack`, not the physical P key. A custom key binding and a client-to-server message are not in the hooks I read.
- **Item id.** `SCYTHE_ITEM` is not set in the code. Give the real scythe item id.
- **Build.** `Cargo.toml` expects the Sunrise SDK at `.sunrise/sdk/api/`, which is not in the repo. Needs Rust 1.95 or newer.

## Hook signatures checked (SDK 814d486, `crates/sunrise-mod-vocab/src/hooks/`)
- `critical_hit(target_kind, vanilla_critical, critical: &mut bool, damage_multiplier: &mut f32)`, flat, both sides.
- `attack_entity(entity, kind, pos, canceled: &mut bool)`, server, cancelable.
- `hurt_enemy(stack, entity, kind)`, server, listen only.
- `input_key(...)`, client, listen only.
- `key_mapping_pre(mapping, pressed, canceled: &mut bool)`, client, cancelable.
