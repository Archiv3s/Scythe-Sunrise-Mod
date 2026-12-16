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
- No cooldown: every right-click that finds a target starts its own pull, so you can stack several chains. The server keeps a `Vec<Pull>` and `level_tick_post` ticks each down separately.
- Driven from `level_tick_post` (server level tick), which applies velocity with `set_delta_movement` + `sync_velocity`.

## Chain effects (client, `submit_custom_geometry`)
- Drawn as engine world geometry (`WorldLine` / `WorldQuad`, unlit, depth tested), not vanilla particles, so a launcher's low-performance particle setting does not cull them.
- The seal is drawn layer by layer to match the reference art: a jagged cracked outer band of purple/white fragments with inward cracks and outward violet wisps, concentric purple rings (0.98x, 0.80x, 0.32x), a ring of 24 small white rune zigzags, a rosette of eight branching white glyphs, a solid white orb quad with a tight white ring and a soft lavender halo ring.
- The seal is alive while open: the outer band breathes, the wisps flicker, the two haze rings pulse in radius and opacity, and the orb bloom pulses.
- On right-click the client picks the same cone target and appends a new effect to a list (`Vec<ClientFx>`); each cast has its own start time, spawn point, target and close timer, so recasts stack instead of replacing the previous one.
- Each cast's spawn point is random on all three axes behind the player's back: 1.1 to 3.4 blocks back, sideways up to 60% of that distance, centre 1.05 to 2.3 blocks above the feet, plus a random tilt of up to 0.5 rad around the vertical axis. It is fixed in the world and does not follow the player.
- The seal fades in and grows over 4 ticks, then spins slowly.
- The chain runs from the seal to the mob's chest as interlocking elliptical links. For the first 6 ticks it shoots out along a slight curve (lateral bulge 10% of its length, downward droop 6%); that curve fades to straight as it attaches, and while attached the chain is a straight taut line that shortens as the mob is pulled in.
- The slash crescent was removed.
- When a chain ends (mob dies, reaches the 1.5-block stop distance, or the 40-tick hold runs out), the last 8 ticks close its seal: it shrinks to about a quarter size and fades to zero, while the chain retracts into the seal. Each seal closes 8 ticks before its own server pull ends.
- Per-cast randomness comes from a counter nonce plus the start time; there is no rng in the vocab.
- Not yet verified in game.

## Sounds
- ScytheMod has no sound files. Its withering code plays only the vanilla `SoundEvents.WITHER_SKELETON_AMBIENT`.
- The mod plays `minecraft:block.chain.break` (pitch 1.2) when the chain fires and `minecraft:block.chain.hit` when the mob reaches the stop distance.
- The Orbital Laser sounds were removed from the plan. They are not withering sounds.

## Not done
- **Other abilities.** The Withering Scythe's minion and other abilities are Java code in ScytheMod and are not ported.
- **Melee crits.** The `critical_hit` hook gets no host handle and no attacker or target id, so the crit burst and crit cut need another hook (`hurt_enemy` or `attack_entity`). `critical_hit` is registered as a no-op.
- **P-key chain pull.** The SDK's key hooks are client-side. Right-click is used instead; no custom key binding or client-to-server message is written.
- **Build.** The real build is done by the GitHub Actions `Build SMOD` workflow. Needs Rust 1.95 or newer.

## Hook signatures checked (SDK 814d486, `crates/sunrise-mod-vocab/src/hooks/`)
- `critical_hit(target_kind, vanilla_critical, critical: &mut bool, damage_multiplier: &mut f32)`, flat, both sides.
- `right_click_item(&self, host: HostSide, event: &mut RightClickItemEvent) -> Flow`, both sides; `RightClickItemEvent { click: RightClick { player, stack, .. } }`.
- `level_tick_post(&self, host: HostSide, event: &mut LevelTickPostEvent)`, both sides.
- `submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>)`, client; `event.view: WorldRenderView` (`game_time`, `camera_forward()`, `camera_left()`, `camera_up()`), `event.draw.lines(&[WorldLine])`, `event.draw.quads(&[WorldQuad])`.
- `attack_entity(entity, kind, pos, canceled: &mut bool)`, server, cancelable.
- `hurt_enemy(stack, entity, kind)`, server, listen only.
- `input_key(...)`, client, listen only.
- `key_mapping_pre(mapping, pressed, canceled: &mut bool)`, client, cancelable.
