# Scythe (Sunrise native mod)

Draft port of the scythe to Sunrise native format. **Not compiled, not run in game.**

## Custom item: Withering Scythe
- `data/scythe/sunrise/item/withering_scythe.json`: item `scythe:withering_scythe`, template `minecraft:netherite_sword` (the source class extends `ScytheSwordItem`, balance uses the Netherite material), max stack 1, rarity epic.
- `assets/scythe/textures/item/withering_scythe.png`: 32x32 texture copied from Archiv3s's ScytheMod. Its license is All Rights Reserved; get permission before publishing.
- `assets/scythe/models/item/withering_scythe.json` and `assets/scythe/items/withering_scythe.json`: item model.
- `assets/scythe/lang/en_us.json`: English name.
- Layout checked against Sunrise SDK 814d486 `docs/modding/src/how-to/content-mods.md` (items in `data/<id>/sunrise/item/`, models and textures under `assets/<id>/`).

## Sounds
- ScytheMod has no sound files. Its withering code plays only the vanilla `SoundEvents.WITHER_SKELETON_AMBIENT`.
- The Orbital Laser sounds were removed from the plan. They are not withering sounds.

## Not done
- **Abilities.** The Withering Scythe's minion and other abilities are Java code in ScytheMod and are not ported.
- **Crit burst and crit cut.** The `critical_hit` hook gets no host handle and no attacker or target id, so these need another hook (`hurt_enemy` or `attack_entity`).
- **P-key chain pull.** The SDK's key hooks are client-side. No custom key binding or client-to-server message is written.
- **Build.** Not compiled. `Cargo.toml` expects the Sunrise SDK at `.sunrise/sdk/api/`. Needs Rust 1.95 or newer.

## Hook signatures checked (SDK 814d486, `crates/sunrise-mod-vocab/src/hooks/`)
- `critical_hit(target_kind, vanilla_critical, critical: &mut bool, damage_multiplier: &mut f32)`, flat, both sides.
- `attack_entity(entity, kind, pos, canceled: &mut bool)`, server, cancelable.
- `hurt_enemy(stack, entity, kind)`, server, listen only.
- `input_key(...)`, client, listen only.
- `key_mapping_pre(mapping, pressed, canceled: &mut bool)`, client, cancelable.
