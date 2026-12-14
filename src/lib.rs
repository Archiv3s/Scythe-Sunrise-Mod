//! Scythe: Sunrise native mod draft, SDK 814d486. Not compiled in game yet.
//!
//! The pinned SDK's `critical_hit` hook is flat: it gets the target kind, vanilla's
//! crit flag, and mutable `critical` and `damage_multiplier`. It gets no host handle
//! and no attacker or target id. So this draft can only observe and adjust the crit.
//! The crit burst, the crit cut and the P-key chain are not written yet.

use mod_api::Hooks;

#[derive(Default)]
struct Mod;

#[mod_api::sunrise_mod]
impl Hooks for Mod {
    /// Melee crits on living targets. Left unchanged for now: the burst and cut need
    /// a host handle and the attacker id, which this hook does not provide.
    fn critical_hit(
        target_kind: &str,
        vanilla_critical: bool,
        critical: &mut bool,
        damage_multiplier: &mut f32,
    ) {
        let _ = (target_kind, vanilla_critical, critical, damage_multiplier);
    }
}
