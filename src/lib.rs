//! Scythe: crit burst and sounds. Sunrise native mod, SDK 814d486.
//! Draft, not compiled. Hook used: `critical_hit`.
use mod_api::prelude::*;
use mod_api::{CriticalHitEvent, HostSide, Hooks};

/// The item the crit effect checks for in the attacker's main hand.
/// Placeholder: replace with the scythe's real item id.
const SCYTHE_ITEM: &str = "minecraft:netherite_hoe";

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    fn critical_hit(&self, host: HostSide<'_>, event: &mut CriticalHitEvent<'_>) {
        if !event.critical {
            return;
        }
        let HostSide::Server(host) = host else {
            return;
        };
        let Some(player) = host.acting_player() else {
            return;
        };
        let Some(name) = player.name(&*host).map(str::to_owned) else {
            return;
        };
        let held = format!("if items entity @s weapon.mainhand {SCYTHE_ITEM}");
        host.commands().run_command(&format!(
            "execute as {name} at @s {held} run playsound scythe:crit player @a ~ ~ ~ 1.0 1.2"
        ));
        host.commands().run_command(&format!(
            "execute as {name} at @s {held} run particle minecraft:crit ~ ~1 ~ 0.4 0.4 0.4 0.3 24 force @a"
        ));
    }
}
