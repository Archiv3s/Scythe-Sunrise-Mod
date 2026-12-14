//! Scythe: Sunrise native mod, pinned to SDK 814d486.
//!
//! Probe commit: reads RightClickItemEvent fields so the build log lists them.
//! No gameplay change yet.

use mod_api::{CriticalHitEvent, Flow, HostSide, Hooks, RightClickItemEvent};

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    /// Melee crits on living targets. Left unchanged for now.
    fn critical_hit(&self, host: HostSide<'_>, event: &mut CriticalHitEvent<'_>) {
        let _ = (host, event);
    }

    /// Right-click with an item. Probe only.
    fn right_click_item(&self, host: HostSide<'_>, event: &mut RightClickItemEvent<'_>) -> Flow {
        let _ = host;
        let _ = event.probe_field_that_does_not_exist;
        Flow::Continue
    }
}
