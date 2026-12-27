use thyllore_vulkan_core::core::RRSwapchain;
use thyllore_vulkan_core::pipeline::RRPipeline;
use thyllore_vulkan_core::render::RRRender;
use thyllore_vulkan_core::resource::GraphicsResources;
use thyllore_vulkan_core::resource::{GpuResource, RRGBuffer};

#[must_use]
#[derive(GpuResource, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct SwapchainState {
    pub swapchain: RRSwapchain,
    #[gpu_resource(skip)]
    pub images_in_flight: Vec<Fence>,
}

impl SwapchainState {
    pub fn new(swapchain: RRSwapchain, image_count: usize) -> Self {
        Self {
            swapchain,
            images_in_flight: vec![Fence::default(); image_count],
        }
    }

    pub fn extent(&self) -> Extent2D {
        self.swapchain.swapchain_extent()
    }

    pub fn image_count(&self) -> usize {
        self.swapchain.swapchain_images().len()
    }
}

#[must_use]
#[derive(GpuResource, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct RenderTargets {
    pub render: RRRender,
    pub gbuffer: Option<RRGBuffer>,
}

impl RenderTargets {
    pub fn new(render: RRRender) -> Self {
        Self {
            render,
            gbuffer: None,
        }
    }

    pub fn set_gbuffer(&mut self, gbuffer: RRGBuffer) {
        self.gbuffer = Some(gbuffer);
    }
}

#[derive(thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct PipelineState {
    pub model_pipeline: RRPipeline,
    pub skinning_pipeline: RRPipeline,
}

impl PipelineState {
    pub fn new(model_pipeline: RRPipeline, skinning_pipeline: RRPipeline) -> Self {
        Self {
            model_pipeline,
            skinning_pipeline,
        }
    }
}

pub struct GpuAssets {
    pub resources: GraphicsResources,
}

impl GpuAssets {
    pub fn new(resources: GraphicsResources) -> Self {
        Self { resources }
    }
}

use crate::ecs::resource::DebugViewState;
use crate::ecs::resource::LightState;
use crate::platform::ImguiData;
use thyllore_vulkan_core::pipeline::SampleCount;
use thyllore_vulkan_core::resource::RayTracingData;
use thyllore_vulkan_core::types::{Extent2D, Fence};

pub struct RayTracingState {
    pub data: RayTracingData,
}

impl RayTracingState {
    pub fn new(data: RayTracingData) -> Self {
        Self { data }
    }

    pub fn is_available(&self) -> bool {
        self.data.is_available()
    }
}

impl Default for RayTracingState {
    fn default() -> Self {
        Self {
            data: RayTracingData::default(),
        }
    }
}

pub struct DebugState {
    pub light: LightState,
    pub view: DebugViewState,
}

impl DebugState {
    pub fn new(light: LightState, view: DebugViewState) -> Self {
        Self { light, view }
    }
}

impl Default for DebugState {
    fn default() -> Self {
        Self {
            light: LightState::default(),
            view: DebugViewState::default(),
        }
    }
}

pub struct ImGuiState {
    pub data: ImguiData,
}

impl ImGuiState {
    pub fn new(data: ImguiData) -> Self {
        Self { data }
    }
}

impl Default for ImGuiState {
    fn default() -> Self {
        Self {
            data: ImguiData::default(),
        }
    }
}

#[derive(thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct RenderConfig {
    pub msaa_samples: SampleCount,
}

impl RenderConfig {
    pub fn new(msaa_samples: SampleCount) -> Self {
        Self { msaa_samples }
    }
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            msaa_samples: SampleCount::One,
        }
    }
}
