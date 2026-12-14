# Scythe (Sunrise native mod)

Draft port of the scythe's crit burst and sounds to Sunrise native format.

**Status:** not compiled, not run in game.

## Known gaps
- `SCYTHE_ITEM` is a placeholder (`minecraft:netherite_hoe`). Set the real item id.
- The `.ogg` files `scythe:fire` and `scythe:lockon` are not in this repo yet. They are copies of `fire.ogg` and `lockon.ogg` from the Orbital Laser mod (MIT, by Stink-O, port by Igor). Add them under `assets/scythe/sounds/` before building.
- `Cargo.toml` expects the Sunrise SDK at `.sunrise/sdk/api/`. It is not included here.
- The P-key chain pull and the crit cut (killing the target) from the old Horizon bundle are not ported yet.
- The hook lookup `acting_player()` is assumed to work inside `critical_hit`; not tested.

## Build
Pin to Sunrise SDK `814d486` (`cargo sunrise-mod build` with that SDK). Needs Rust 1.95 or newer.
