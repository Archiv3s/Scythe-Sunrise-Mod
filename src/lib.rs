//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! `critical_hit` gets the host side and the crit event, with no attacker or
//! target id, so it only observes for now.
//!
//! `use_item` is the right-click trigger. The ability effect is not written yet,
//! so this hook changes nothing in game.

use mod_api::{CriticalHitEvent, Hand, HostSide, Hooks, InteractionResult, ItemStack};

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    /// Melee crits on living targets. Left unchanged for now.
    fn critical_hit(&self, host: HostSide<'_>, event: &mut CriticalHitEvent<'_>) {
        let _ = (host, event);
    }

    /// Right-click with an item. Trigger wired; no effect yet.
    fn use_item(
        &self,
        stack: &ItemStack,
        hand: Hand,
        player: u128,
        player_entity_id: i32,
        result: &mut Option<InteractionResult>,
    ) {
        let _ = (stack, hand, player, player_entity_id, result);
    }
}
