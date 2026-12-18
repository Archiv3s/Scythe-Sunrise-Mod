# Scythe (Sunrise native mod)

Draft port of the scythe to Sunrise native format. Compiles against SDK 814d486 (the `Build SMOD` workflow passes); not yet run in game.

## Download the latest build (no Starling compile)

Every green `Build SMOD` run republishes `scythe.smod` to the rolling `latest` release, so the link below always serves the newest build:

https://github.com/Archiv3s/Scythe-Sunrise-Mod/releases/latest/download/scythe.smod

The release page is https://github.com/Archiv3s/Scythe-Sunrise-Mod/releases/tag/latest

## Custom item: Withering Scythe
- `data/scythe/sunrise/item/withering_scythe.json`: item `scythe:withering_scythe`, template `minecraft:netherite_sword` (the source class extends `ScytheSwordItem`, balance uses the Netherite material), max stack 1, rarity epic.
- `assets/scythe/textures/item/withering_scythe.png`: 32x32 texture copied from Archiv3s's ScytheMod. Its license is All Rights Reserved; get permission before publishing.
- `assets/scythe/models/item/withering_scythe.json` and `assets/scythe/items/withering_scythe.json`: item model.
- `assets/scythe/lang/en_us.json`: English name.
- Layout checked against Sunrise SDK 814d486 `docs/modding/src/how-to/content-mods.md` (items in `data/<id>/sunrise/item/`, models and textures under `assets/<id>/`).

## Skill wheel (crouch + right-click with the scythe)
- Client: crouch + right-click with the Withering Scythe toggles a radial wheel over the HUD. While it is open the pointer is freed (`set_mouse_grabbed(false)`); left-click picks the slice under the cursor and closes the wheel, right-click closes it without picking. Either way the mouse is grabbed again and the click is cancelled in `mouse_button_pre`.
- The wheel is drawn in `render_gui_post`: five slices (`SLICE_COLORS`, highlighted when hovered, `SLICE_ACTIVE_COLORS` for the picked skill) around an open book in the middle (two pages, a dark violet cover and a spine), with a description panel for the hovered skill.
- Slices, clockwise from the top: **CHAIN** (the chain pull), **DEATH SLASH**, **DEATH ANGEL WINGS**, **EMPTY** (fourth skill not designed yet), **SACRIFICIAL** (20 minute cooldown).
- Server: a right-click while the shift key / sneak flag is down does nothing, so crouch + right-click never casts the chain.
- Only the chain skill is implemented; the picked skill is stored in `State.active_skill` and the other three are names and descriptions on the wheel for now.

## Chain pull (right-click with the Withering Scythe)
- Server-side `right_click_item` hook. Only fires when the held stack is `scythe:withering_scythe`.
- Finds the nearest living non-player mob within 16 blocks and inside a 30-degree cone ahead of the player's look direction.
- At most **3 seals** can be live at once (`MAX_ACTIVE_PULLS`). A fourth right-click while three are live does nothing.
- Every successful single cast starts a **12-second cooldown** (`COOLDOWN_TICKS = 240`), but the countdown only starts when the **last seal of the sequence closes** — so the combo below is not blocked by the cooldown of its first cast.
- Each single cast picks a random seal centre anywhere within **3.6 blocks** of the player: a uniform point in a ball of radius 1.0 to 3.6 centred on the chest (`SEAL_SPAWN_CENTER_Y = 1.2`), clamped so it never drops below 0.4 blocks above the feet. It is fixed in the world at cast time and does not follow the player. Client and server derive the same point from a shared seed, so the pull target and the drawn seal agree.
- The pull moves the mob **toward the seal's centre** (not the player) for up to 40 ticks (2 s). It stops at 1.5 blocks from the seal centre, on death, or when the owner is gone.
- Driven from `level_tick_post` (server level tick), which applies velocity with `set_delta_movement` + `sync_velocity`.

## Hold combo
- **Recast before the first seal's 2 seconds run out** (i.e. while it is still pulling, before its 8-tick close starts): the mob the first seal caught is **locked** — pinned where it stands (anchor = its position at the moment of the recast, within 0.35 blocks) — and the new seal opens on a ring **1.1–1.8 blocks around that mob's chest**, not near the player. The first seal and chain stay.
- While a target is locked, every further right-click refreshes the lock and opens another seal around the same mob while under the 3-seal cap. No target pick or cone check is needed for these; the extra seals hit the locked mob.
- The lock **lasts as long as right-clicks keep arriving**: a 12-tick window (`LOCK_HOLD_GRACE_TICKS`) is refreshed by each right-click, so holding or repeatedly tapping right-click keeps the mob pinned. Once 12 ticks pass without a right-click (or the mob dies), the lock lets go and **every seal of the target closes over 8 ticks** (shrink, fade, chain retract) like a normal ending. Then the 12 s cooldown starts.
- A combo cast is only available while the first seal is still in its 40-tick window (not yet closing, alive target, same owner). A cast with no live seal is the normal single cast and is subject to the cooldown.

## Chain effects (client, `submit_custom_geometry`)
- Drawn as engine world geometry (`WorldLine` / `WorldQuad`, unlit, depth tested), not vanilla particles, so a launcher's low-performance particle setting does not cull them.
- The seal is drawn layer by layer to match the reference art: a jagged cracked outer band of purple/white fragments with inward cracks and outward violet wisps, concentric purple rings (0.98x, 0.80x, 0.32x), a ring of 24 small white rune zigzags, a rosette of eight branching white glyphs, a solid white orb quad with a tight white ring and a soft lavender halo ring.
- The seal's plane is not locked to vertical: its normal points at the target's chest, so the disc faces the target on any axis (side, tilted, level). It is re-aimed every frame while the target moves, so the seal turns to keep its face on the mob.
- The seal is alive while open: the outer band breathes, the wisps flicker, the two haze rings pulse in radius and opacity, and the orb bloom pulses.
- On right-click the client picks the same cone target and appends a new effect to a list (`Vec<ClientFx>`); each cast has its own start time, spawn point, target and close timer. Up to 3 are live at once, matching the server. A recast while one is live mirrors the server: the lock is set, the seal opens around the mob, and every seal of a locked target stays open until the lock lets go (12 ticks after the last right-click), then closes over 8 ticks.
- The seal fades in and grows over 4 ticks, then spins slowly.
- The chain runs from the seal to the mob's chest as interlocking elliptical links. For the first 6 ticks it shoots out along a slight curve (lateral bulge 10% of its length, downward droop 6%); that curve fades to straight as it attaches, and while attached the chain is a straight taut line that shortens as the mob is pulled in toward the seal.
- The slash crescent was removed.
- When a chain ends (mob dies, reaches the 1.5-block stop distance from the seal, or the 40-tick hold runs out), the last 8 ticks close its seal: it shrinks to about a quarter size and fades to zero, while the chain retracts into the seal. Each seal closes 8 ticks before its own server pull ends.
- Per-cast randomness comes from a counter nonce plus a quantized player position; there is no rng in the vocab.
- Not yet verified in game.

## Sounds
- ScytheMod has no sound files. Its withering code plays only the vanilla `SoundEvents.WITHER_SKELETON_AMBIENT`.
- The mod plays `minecraft:block.chain.break` (pitch 1.2) when the chain fires and `minecraft:block.chain.hit` when the mob reaches the stop distance.
- The Orbital Laser sounds were removed from the plan. They are not withering sounds.

## Not done
- **Other skills.** Death Slash, Death Angel Wings and Sacrificial are only names and descriptions on the wheel so far.
- **Minion abilities.** The Withering Scythe's minion and other abilities are Java code in ScytheMod and are not ported.
- **Melee crits.** The `critical_hit` hook gets no host handle and no attacker or target id, so the crit burst and crit cut need another hook (`hurt_enemy` or `attack_entity`). `critical_hit` is registered as a no-op.
- **P-key chain pull.** The SDK's key hooks are client-side. Right-click is used instead; no custom key binding or client-to-server message is written.
- **Build.** The real build is done by the GitHub Actions `Build SMOD` workflow. Needs Rust 1.95 or newer.

## Hook signatures checked (SDK 814d486, `crates/sunrise-mod-vocab/src/hooks/`)
- `right_click_item(&self, host: HostSide<'_>, event: &mut RightClickItemEvent<'_>) -> Flow`, both sides.
- `mouse_button_pre(&self, host: &mut dyn ClientHost, event: &mut MouseButtonPreEvent) -> Flow`, client.
- `render_gui_post(&self, host: &dyn ClientHost, event: &mut RenderGuiPostEvent<'_>)`, client.
- `level_tick_post(&self, host: HostSide<'_>, event: &mut LevelTickPostEvent)`, both sides.
- `submit_custom_geometry(&self, host: &dyn ClientHost, event: &mut SubmitCustomGeometryEvent<'_>)`, client.
- `critical_hit(target_kind, vanilla_critical, critical: &mut bool, damage_multiplier: &mut f32)`, flat, both sides.
- `attack_entity(entity, kind, pos, canceled: &mut bool)`, server, cancelable.
- `hurt_enemy(stack, entity, kind)`, server, listen only.
- `input_key(...)`, client, listen only.
- `key_mapping_pre(mapping, pressed, canceled: &mut bool)`, client, cancelable.

## Settings (Options > Mods -> Scythe -> Config)

All skill cooldowns are editable in seconds for testing, under one "Cooldowns (testing)" heading:

- **Chain cooldown:** 0 to 120 s, step 0.5, default 12 s. Starts when the last seal of a sequence closes.
- **Death Slash cooldown:** 0 to 60 s, step 0.5, default 1 s.
- **Death Angel Wings cooldown:** 0 to 120 s, step 0.5, default 3 s.
- **Sacrificial cooldown:** 0 to 3600 s, step 5, default 1200 s (20 minutes).

0 means the skill can be used again immediately. Slash, wings and Sacrificial read the setting when cast; the chain cooldown reads it when the cooldown starts. The wheel's COOLDOWN line shows the current values.

## Death Angel Wings (rework)

- Golden feathered wings: each wing is ten feather quads fanning off a curved arm bone (root -> wrist -> tip), with a gold arm line, gold shaft lines and a soft golden glow sheet behind them. Colours: `COLOR_WING` (ivory-gold fill), `COLOR_WING_EDGE` (gold lines), `COLOR_WING_GLOW` (low-alpha gold glow).
- Wings are anchored on the back from the body's horizontal facing (yaw only). Pitch is ignored, so looking up or down no longer swings the wings through the body.
- First cast spreads them from the back over 10 ticks; while flying they flap, standing still they sway gently.
- Casting again starts a fold: over `WINGS_FOLD_TICKS` (10 ticks, 0.5 s) they shrink and fade back into the back, then are removed. Casting while a fold is running starts a fresh spread.
