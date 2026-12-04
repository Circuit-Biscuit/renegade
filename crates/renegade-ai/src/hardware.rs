//! The hardware probe's numbers and the tier they make (the spec's Hardware probe). Reading
//! them is the app's (Win32 calls, rule 3); deciding is here, where it is tested.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::{Catalog, Role, Roles};

const GB: u64 = 1024;

/// What the probe read, in MB.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hardware {
    pub ram_mb: u64,
    pub free_ram_mb: u64,
    pub cpu: String,
    pub cores: usize,
    pub gpus: Vec<Gpu>,
    /// On the drive the models would go to.
    pub free_disk_mb: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    /// Dedicated memory. Integrated graphics report a small carve-out, or none.
    pub memory_mb: u64,
}

/// At or above each line, in GB as the spec's table gives them, the tier. A 16 GB machine
/// reports a little less than 16 GB to the system, so each line allows a tenth below it.
const GPU_TIERS: [(u64, u8); 4] = [(24, 4), (12, 3), (6, 2), (4, 1)];
// ponytail: no unified memory (Apple Silicon, the spec's tier 3 at 32 GB) while Renegade is
// Windows only; add the line with the macOS probe.
const RAM_TIERS: [(u64, u8); 2] = [(16, 2), (8, 1)];

fn tier_by(memory_mb: u64, lines: &[(u64, u8)]) -> u8 {
    lines
        .iter()
        .find(|(gb, _)| memory_mb * 10 >= gb * GB * 9)
        .map_or(0, |(_, tier)| *tier)
}

impl Hardware {
    /// The spec's tier, 0 to 4: the better of what the largest GPU's memory and what the RAM
    /// can hold. GPUs are not added together.
    // ponytail: the largest GPU alone; Ollama can split a model across two, at a cost in speed.
    // Count both when a tier's pick is measured to run well that way.
    pub fn tier(&self) -> u8 {
        let gpu = self.gpus.iter().map(|g| g.memory_mb).max().unwrap_or(0);
        tier_by(gpu, &GPU_TIERS).max(tier_by(self.ram_mb, &RAM_TIERS))
    }
}

/// The `models` pack's pick for one tier: a model by role.
#[derive(Clone, Debug, Deserialize)]
pub struct TierPick {
    pub tier: u8,
    #[serde(flatten)]
    pub roles: BTreeMap<Role, String>,
}

impl Catalog {
    /// The pack's models for a tier; the highest tier it has at or below it.
    pub fn pick(&self, tier: u8) -> Roles {
        let pick = self
            .tiers
            .iter()
            .filter(|t| t.tier <= tier)
            .max_by_key(|t| t.tier);
        Roles(pick.map(|p| p.roles.clone()).unwrap_or_default())
    }

    /// What downloading the models of `roles` takes, each model once, in MB. Models the
    /// catalog does not know count nothing.
    pub fn download_mb(&self, roles: &Roles) -> u64 {
        let names: BTreeSet<&str> = roles.0.values().map(String::as_str).collect();
        self.models
            .iter()
            .filter(|m| names.contains(m.name.as_str()))
            .map(|m| m.download_mb)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(name: &str, memory_mb: u64) -> Gpu {
        Gpu {
            name: name.into(),
            memory_mb,
        }
    }

    fn machine(ram_gb: u64, gpus: Vec<Gpu>) -> Hardware {
        // As Windows reports them: a little under the label.
        Hardware {
            ram_mb: ram_gb * 1024 - 200,
            gpus,
            cores: 8,
            ..Hardware::default()
        }
    }

    #[test]
    fn tiers_of_typical_machines() {
        // Integrated graphics only: the RAM decides.
        assert_eq!(machine(4, vec![gpu("Integrated", 128)]).tier(), 0);
        assert_eq!(machine(8, vec![gpu("Integrated", 128)]).tier(), 1);
        assert_eq!(machine(16, vec![gpu("Integrated", 2048)]).tier(), 2);
        assert_eq!(machine(64, vec![]).tier(), 2);
        // One discrete GPU.
        assert_eq!(machine(8, vec![gpu("4 GB", 4096)]).tier(), 1);
        assert_eq!(machine(8, vec![gpu("8 GB", 8192)]).tier(), 2);
        assert_eq!(machine(32, vec![gpu("12 GB", 12_288)]).tier(), 3);
        assert_eq!(machine(16, vec![gpu("24 GB", 24_576)]).tier(), 4);
        // Two GPUs: the larger counts, not the sum.
        assert_eq!(
            machine(16, vec![gpu("Integrated", 512), gpu("12 GB", 12_288)]).tier(),
            3
        );
        assert_eq!(
            machine(16, vec![gpu("8 GB", 8192), gpu("8 GB", 8192)]).tier(),
            2
        );
    }

    #[test]
    fn the_seed_packs_pick_for_each_tier() {
        let catalog =
            Catalog::from_pack(include_str!("../../../packs/models/models.json")).unwrap();
        for tier in 0..=4 {
            let roles = catalog.pick(tier);
            for role in [Role::Think, Role::Fast, Role::Embed] {
                assert!(
                    roles.model(role).is_some(),
                    "tier {tier} has no {role:?} model"
                );
            }
            assert!(catalog.download_mb(&roles) > 0);
        }
        // A tier past the pack's last gets its last.
        assert_eq!(catalog.pick(9), catalog.pick(4));
    }

    #[test]
    fn a_model_in_two_roles_is_downloaded_once() {
        let catalog = Catalog::from_pack(
            r#"{"probes":[],"models":[
                {"name":"a","roles":["think","fast"],"downloadMb":100},
                {"name":"e","roles":["embed"],"downloadMb":10}
            ],"tiers":[{"tier":1,"think":"a","fast":"a","embed":"e"}]}"#,
        )
        .unwrap();
        assert_eq!(catalog.download_mb(&catalog.pick(1)), 110);
        assert_eq!(catalog.pick(0), Roles::default());
    }
}
