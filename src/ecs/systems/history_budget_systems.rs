use std::sync::OnceLock;

use sysinfo::{MemoryRefreshKind, RefreshKind, System};

use crate::ecs::resource::{EditHistory, HistoryMemoryShare};
use crate::ecs::world::World;
use thyllore_vulkan_core::core::DeviceMemoryBudget;

/// Bounds what the undo history keeps alive by the memory of this machine as it is now. A device that
/// does not report its budget leaves the device memory of the history unbounded.
pub fn limit_history_memory(world: &World, device_memory: Option<DeviceMemoryBudget>) {
    let share = *world.resource::<HistoryMemoryShare>();
    let mut history = world.resource_mut::<EditHistory>();
    let held_device_bytes = history.held_bytes().gpu;

    history.limit_held_memory(
        read_physical_ram_bytes().map(|ram_bytes| share_of(ram_bytes, share)),
        device_memory.map(|memory| device_memory_limit(memory, held_device_bytes, share)),
    );
}

/// The device usage already counts what the history holds: the history may take what the rest leaves.
fn device_memory_limit(
    memory: DeviceMemoryBudget,
    held_device_bytes: u64,
    share: HistoryMemoryShare,
) -> u64 {
    let used_outside_history = memory.usage_bytes.saturating_sub(held_device_bytes);
    let free_to_history = memory.budget_bytes.saturating_sub(used_outside_history);

    share_of(memory.budget_bytes, share).min(free_to_history)
}

fn share_of(bytes: u64, share: HistoryMemoryShare) -> u64 {
    bytes / share.divisor.max(1)
}

fn read_physical_ram_bytes() -> Option<u64> {
    static PHYSICAL_RAM_BYTES: OnceLock<Option<u64>> = OnceLock::new();

    *PHYSICAL_RAM_BYTES.get_or_init(|| {
        let memory_only =
            RefreshKind::nothing().with_memory(MemoryRefreshKind::nothing().with_ram());
        let system = System::new_with_specifics(memory_only).ok()?;

        Some(system.total_memory()).filter(|bytes| *bytes > 0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EIGHTH: HistoryMemoryShare = HistoryMemoryShare { divisor: 8 };

    #[test]
    fn the_device_limit_is_the_share_of_the_budget_while_that_much_is_free() {
        let roomy = DeviceMemoryBudget {
            budget_bytes: 8000,
            usage_bytes: 1000,
        };

        assert_eq!(device_memory_limit(roomy, 0, EIGHTH), 1000);
    }

    #[test]
    fn the_device_limit_is_what_is_free_when_less_than_the_share_is() {
        let crowded = DeviceMemoryBudget {
            budget_bytes: 8000,
            usage_bytes: 7600,
        };

        assert_eq!(device_memory_limit(crowded, 0, EIGHTH), 400);
    }

    #[test]
    fn the_device_limit_counts_what_the_history_holds_as_free_to_it() {
        let crowded_by_history = DeviceMemoryBudget {
            budget_bytes: 8000,
            usage_bytes: 7600,
        };

        assert_eq!(device_memory_limit(crowded_by_history, 500, EIGHTH), 900);
    }

    #[test]
    fn the_device_limit_leaves_out_what_the_rest_uses_over_the_budget() {
        let over_budget = DeviceMemoryBudget {
            budget_bytes: 8000,
            usage_bytes: 8500,
        };

        assert_eq!(device_memory_limit(over_budget, 800, EIGHTH), 300);
    }

    #[test]
    fn limiting_the_history_keeps_its_entry_count_limit() {
        let mut world = World::new();
        world.insert_resource(EditHistory::new(3));
        world.insert_resource(HistoryMemoryShare::default());

        limit_history_memory(&world, None);

        assert!(world.resource::<EditHistory>().held_bytes() == Default::default());
    }
}
