//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! `critical_hit` observes only: it gets the host side and the crit event,
//! with no attacker or target id.
//!
//! `right_click_item` is the right-click trigger. It gets the click (player,
//! stack, hand) but no host, so it cannot damage mobs or spawn particles.
//! The ability effect is not written yet, so this hook changes nothing in game.

use mod_api::{CriticalHitEvent, HostSide, Hooks, InteractionResult, ItemClick};

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    /// Melee crits on living targets. Left unchanged for now.
    fn critical_hit(&self, host: HostSide<'_>, event: &mut CriticalHitEvent<'_>) {
        let _ = (host, event);
    }

    /// Right-click with an item. Trigger wired; no effect yet.
    fn right_click_item(
        &self,
        click: &ItemClick<'_>,
        cancellation_result: &mut InteractionResult,
        canceled: &mut bool,
    ) {
        let _ = (click, cancellation_result, canceled);
    }
}
