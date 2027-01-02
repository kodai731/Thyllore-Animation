pub use crate::ecs::systems::flame::gpu_targets::FlameRenderTargets;

use crate::ecs::systems::flame::descriptors::RRFlameDescriptorSet;
use crate::gpu_resource;
use thyllore_effect_core::flame::FlameUBO;
use thyllore_vulkan_core::pipeline::RRPipeline;
use thyllore_vulkan_core::resource::{GpuResource, RRImage, UniformBuffer};

#[must_use]
#[derive(Debug, Default, GpuResource, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct FlameGpuState {
    pub shading_pipeline: Option<RRPipeline>,
    pub descriptor: Option<RRFlameDescriptorSet>,
    pub ubo: Option<UniformBuffer<FlameUBO>>,
    pub sdf: RRImage,
}

gpu_resource!(FlameGpuState);
