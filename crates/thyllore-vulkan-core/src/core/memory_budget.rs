use super::device::RRDevice;
use crate::types::Instance;
use crate::vulkan::*;
use vulkanalia::vk::InstanceV1_1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemoryBudgetSupport {
    Reported,
    NotReported,
}

/// What the driver lets this process use of the device-local heaps, and what the process uses of it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceMemoryBudget {
    pub budget_bytes: u64,
    pub usage_bytes: u64,
}

impl DeviceMemoryBudget {
    pub fn free_bytes(&self) -> u64 {
        self.budget_bytes.saturating_sub(self.usage_bytes)
    }
}

pub(crate) unsafe fn find_memory_budget_support(
    instance: &Instance,
    physical_device: vk::PhysicalDevice,
) -> MemoryBudgetSupport {
    let is_reported = instance
        .raw()
        .enumerate_device_extension_properties(physical_device, None)
        .is_ok_and(|extensions| {
            extensions
                .iter()
                .any(|extension| extension.extension_name == vk::EXT_MEMORY_BUDGET_EXTENSION.name)
        });

    if is_reported {
        MemoryBudgetSupport::Reported
    } else {
        MemoryBudgetSupport::NotReported
    }
}

impl RRDevice {
    /// None on a device without `VK_EXT_memory_budget`.
    pub unsafe fn query_device_local_memory_budget(
        &self,
        instance: &Instance,
    ) -> Option<DeviceMemoryBudget> {
        match self.memory_budget_support {
            MemoryBudgetSupport::Reported => {}
            MemoryBudgetSupport::NotReported => return None,
        }

        let mut heap_budgets = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::builder();
        let mut properties =
            vk::PhysicalDeviceMemoryProperties2::builder().push_next(&mut heap_budgets);
        instance
            .raw()
            .get_physical_device_memory_properties2(self.physical_device, &mut properties);

        let memory = properties.memory_properties;
        let device_local_heaps = (0..memory.memory_heap_count as usize).filter(|&heap| {
            memory.memory_heaps[heap]
                .flags
                .contains(vk::MemoryHeapFlags::DEVICE_LOCAL)
        });
        let total = device_local_heaps.fold(
            DeviceMemoryBudget {
                budget_bytes: 0,
                usage_bytes: 0,
            },
            |total, heap| DeviceMemoryBudget {
                budget_bytes: total.budget_bytes + heap_budgets.heap_budget[heap],
                usage_bytes: total.usage_bytes + heap_budgets.heap_usage[heap],
            },
        );

        Some(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_bytes_are_zero_when_the_usage_exceeds_the_budget() {
        let over = DeviceMemoryBudget {
            budget_bytes: 10,
            usage_bytes: 12,
        };
        let under = DeviceMemoryBudget {
            budget_bytes: 10,
            usage_bytes: 4,
        };

        assert_eq!(over.free_bytes(), 0);
        assert_eq!(under.free_bytes(), 6);
    }
}
