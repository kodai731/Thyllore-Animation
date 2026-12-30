use thyllore_vulkan_core::raytracing::ProceduralBounds;

/// The GPU primitives the acceleration structures were last built with, by the bounds each was built in.
#[derive(Clone, Debug, Default, PartialEq, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct BuiltGpuPrimitives {
    pub bounds: Vec<Option<ProceduralBounds>>,
}

crate::startup_resource!(BuiltGpuPrimitives, CoreResources);
