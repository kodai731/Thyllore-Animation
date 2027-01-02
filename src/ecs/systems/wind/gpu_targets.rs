use anyhow::Result;

use thyllore_effect_core::wind::{
    WIND_SHADOW_VOLUME_HEIGHT, WIND_SHADOW_VOLUME_RADIAL, WIND_SHADOW_VOLUME_SLOTS,
    WIND_SHADOW_VOLUME_THETA,
};
use thyllore_vulkan_core::core::RRDevice;
use thyllore_vulkan_core::render::{create_color_overlay_render_pass, ColorOverlayPassDesc};
use thyllore_vulkan_core::resource::VolumeUsage;
use thyllore_vulkan_core::resource::{GpuResource, VolumeImage};
use thyllore_vulkan_core::types::{Extent3D, Format, Instance, HDR_FORMAT};

pub(crate) const WIND_SHADOW_VOLUME_FORMAT: Format = Format::R16G16_SFLOAT;

pub(crate) fn wind_shadow_volume_extent() -> Extent3D {
    Extent3D {
        width: WIND_SHADOW_VOLUME_RADIAL * WIND_SHADOW_VOLUME_SLOTS,
        height: WIND_SHADOW_VOLUME_HEIGHT,
        depth: WIND_SHADOW_VOLUME_THETA,
    }
}

/// Render pass and framebuffer that blend the wind resolve pass onto the HDR color image,
/// the reduced resolution render pass used by the upsampled resolve path, and the
/// shadow volume baked once per frame for every instance slot.
#[must_use]
#[derive(Debug, Default, GpuResource, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct WindRenderTargets {
    pub(crate) render_pass: thyllore_vulkan_core::types::RenderPass,
    pub framebuffer: thyllore_vulkan_core::types::Framebuffer,
    pub reduced: thyllore_vulkan_core::renderer::ReducedResolveTarget,
    pub shadow_volume: VolumeImage,
    #[gpu_resource(skip)]
    pub width: u32,
    #[gpu_resource(skip)]
    pub height: u32,
}

crate::gpu_resource!(WindRenderTargets);

impl WindRenderTargets {
    pub fn render_pass(&self) -> thyllore_vulkan_core::types::RenderPass {
        self.render_pass
    }

    pub fn extent(&self) -> thyllore_vulkan_core::types::Extent2D {
        thyllore_vulkan_core::types::Extent2D {
            width: self.width,
            height: self.height,
        }
    }

    pub fn overlay_pass(&self) -> thyllore_vulkan_core::renderer::OverlayPass {
        thyllore_vulkan_core::renderer::OverlayPass::new(
            self.render_pass,
            self.framebuffer,
            self.extent(),
            thyllore_vulkan_core::renderer::OverlayAttachmentLoad::Keep,
        )
    }
}

pub(crate) unsafe fn create_wind_render_targets(
    instance: &Instance,
    rrdevice: &RRDevice,
    width: u32,
    height: u32,
    hdr_image_view: thyllore_vulkan_core::types::ImageView,
) -> Result<WindRenderTargets> {
    let render_pass =
        create_color_overlay_render_pass(rrdevice, ColorOverlayPassDesc::preserved(HDR_FORMAT))?;
    let framebuffer = thyllore_vulkan_core::render::create_framebuffer(
        rrdevice,
        render_pass,
        hdr_image_view,
        thyllore_vulkan_core::types::Extent2D { width, height },
    )?;

    let reduced = thyllore_vulkan_core::renderer::ReducedResolveTarget::new(rrdevice, HDR_FORMAT)?;

    let shadow_volume = VolumeImage::new(
        instance,
        rrdevice,
        wind_shadow_volume_extent(),
        WIND_SHADOW_VOLUME_FORMAT,
        VolumeUsage::StorageSampled,
    )?;

    log!("Created wind render targets: {}x{}", width, height);
    Ok(WindRenderTargets {
        render_pass,
        framebuffer,
        reduced,
        shadow_volume,
        width,
        height,
    })
}

pub(crate) unsafe fn recreate_wind_framebuffer(
    rrdevice: &RRDevice,
    targets: &mut WindRenderTargets,
    hdr_view: thyllore_vulkan_core::types::ImageView,
    width: u32,
    height: u32,
) -> Result<()> {
    thyllore_vulkan_core::render::destroy_framebuffer(rrdevice, &mut targets.framebuffer);
    targets.framebuffer = thyllore_vulkan_core::render::create_framebuffer(
        rrdevice,
        targets.render_pass,
        hdr_view,
        thyllore_vulkan_core::types::Extent2D { width, height },
    )?;
    targets.width = width;
    targets.height = height;
    Ok(())
}
