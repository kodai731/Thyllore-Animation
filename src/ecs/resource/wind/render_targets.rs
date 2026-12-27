use thyllore_effect_core::wind::WindUBO;
use thyllore_vulkan_core::descriptor::{OverlayUpsampleDescriptorSet, ReflectedDescriptorSets};
use thyllore_vulkan_core::pipeline::RRPipeline;
use thyllore_vulkan_core::resource::{GpuResource, UniformBuffer};

use crate::ecs::resource::BoundGenerations;
use crate::ecs::systems::wind::descriptors::WindResolveDescriptorSet;
pub use crate::ecs::systems::wind::gpu_targets::WindRenderTargets;
use crate::gpu_resource;

/// Pipelines, descriptor sets and the per-instance UBO of the wind passes.
#[must_use]
#[derive(Debug, Default, GpuResource, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct WindGpuState {
    pub ubo: Option<UniformBuffer<WindUBO>>,
    pub resolve_pipeline: Option<RRPipeline>,
    pub resolve_descriptor: Option<WindResolveDescriptorSet>,
    pub shadow_bake_pipeline: Option<RRPipeline>,
    pub shadow_bake_descriptor: Option<ReflectedDescriptorSets>,
    pub upsample_pipeline: Option<RRPipeline>,
    pub upsample_descriptor: Option<OverlayUpsampleDescriptorSet>,
    #[gpu_resource(skip)]
    pub upsample_bound: BoundGenerations,
}

gpu_resource!(WindGpuState);
