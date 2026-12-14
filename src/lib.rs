//! Scythe: Sunrise native mod draft, SDK 814d486. Not compiled in game yet.
//!
//! The pinned SDK's `critical_hit` hook gets the host side and the crit event, with no
//! attacker or target id. So this draft only observes it. The crit burst, the crit cut
//! and the P-key chain are not written yet.

use mod_api::{CriticalHitEvent, HostSide, Hooks};

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    /// Melee crits on living targets. Left unchanged for now.
    fn critical_hit(&self, host: HostSide<'_>, event: &mut CriticalHitEvent<'_>) {
        let _ = (host, event);
    }
}
