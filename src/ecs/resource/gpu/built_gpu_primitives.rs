use thyllore_vulkan_core::raytracing::ProceduralBounds;

/// The GPU primitives the acceleration structures hold an instance of, by the bounds each instance has or
/// is owed by the next submitted command buffer.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct BuiltGpuPrimitives {
    pub bounds: Vec<Option<ProceduralBounds>>,
}

crate::startup_resource!(BuiltGpuPrimitives, CoreResources);
