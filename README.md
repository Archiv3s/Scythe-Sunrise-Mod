# Scythe (Sunrise native mod)

Draft port of the scythe to Sunrise native format. Compiles against SDK 814d486 (the `Build SMOD` workflow passes); not yet run in game.

## Custom item: Withering Scythe
- `data/scythe/sunrise/item/withering_scythe.json`: item `scythe:withering_scythe`, template `minecraft:netherite_sword` (the source class extends `ScytheSwordItem`, balance uses the Netherite material), max stack 1, rarity epic.
- `assets/scythe/textures/item/withering_scythe.png`: 32x32 texture copied from Archiv3s's ScytheMod. Its license is All Rights Reserved; get permission before publishing.
- `assets/scythe/models/item/withering_scythe.json` and `assets/scythe/items/withering_scythe.json`: item model.
- `assets/scythe/lang/en_us.json`: English name.
- Layout checked against Sunrise SDK 814d486 `docs/modding/src/how-to/content-mods.md` (items in `data/<id>/sunrise/item/`, models and textures under `assets/<id>/`).

## Chain pull (right-click with the Withering Scythe)
- Server-side `right_click_item` hook. Only fires when the held stack is `scythe:withering_scythe`.
- Finds the nearest living non-player mob within 16 blocks and inside a 30-degree cone ahead of the player's look direction.
- Pulls it toward the player's eyes for up to 40 ticks (2 s), stopping at 1.5 blocks, on death, or when the owner is gone.
- 5 second cooldown per player; the cooldown only starts when a target is found.
- Driven from `level_tick_post` (server level tick), which decrements the cooldown and applies velocity with `set_delta_movement` + `sync_velocity`.
- One pull at a time across the server (single global slot in `STATE`).

## Sounds
- ScytheMod has no sound files. Its withering code plays only the vanilla `SoundEvents.WITHER_SKELETON_AMBIENT`.
- The Orbital Laser sounds were removed from the plan. They are not withering sounds.

## Not done
- **Other abilities.** The Withering Scythe's minion and other abilities are Java code in ScytheMod and are not ported.
- **Melee crits.** The `critical_hit` hook gets no host handle and no attacker or target id, so the crit burst and crit cut need another hook (`hurt_enemy` or `attack_entity`). `critical_hit` is registered as a no-op.
- **P-key chain pull.** The SDK's key hooks are client-side. Right-click is used instead; no custom key binding or client-to-server message is written.
- **Build.** `cargo sunrise-mod check` passes against SDK 814d486 (no errors). `cargo sunrise-mod build` needs a linker, so the real build is done by the GitHub Actions `Build SMOD` workflow. Needs Rust 1.95 or newer.

## Hook signatures checked (SDK 814d486, `crates/sunrise-mod-vocab/src/hooks/`)
- `critical_hit(target_kind, vanilla_critical, critical: &mut bool, damage_multiplier: &mut f32)`, flat, both sides.
- `right_click_item(&self, host: HostSide, event: &mut RightClickItemEvent) -> Flow`, both sides; `RightClickItemEvent { click: RightClick { player, stack, .. } }`.
- `level_tick_post(&self, host: HostSide, event: &mut LevelTickPostEvent)`, both sides.
- `attack_entity(entity, kind, pos, canceled: &mut bool)`, server, cancelable.
- `hurt_enemy(stack, entity, kind)`, server, listen only.
- `input_key(...)`, client, listen only.
- `key_mapping_pre(mapping, pressed, canceled: &mut bool)`, client, cancelable.
