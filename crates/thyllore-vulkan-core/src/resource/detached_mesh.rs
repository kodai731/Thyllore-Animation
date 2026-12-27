use vulkanalia::prelude::v1_0::*;

use crate::core::RRDevice;
use crate::descriptor::Material;
use crate::resource::{GpuResource, MeshBuffer};

/// A mesh and its material taken out of `GraphicsResources`: alive on the device, drawn by nothing, and
/// still the owner of its mesh index.
#[must_use]
#[derive(Debug)]
pub struct DetachedMesh {
    pub(crate) mesh_index: usize,
    pub(crate) buffer: MeshBuffer,
    pub(crate) material: Option<Material>,
    pub(crate) material_layout: vk::DescriptorSetLayout,
}

impl DetachedMesh {
    pub fn mesh_index(&self) -> usize {
        self.mesh_index
    }

    /// The vertex and index buffers; the texture image is not counted.
    pub fn gpu_bytes(&self) -> u64 {
        self.buffer.vertex_and_index_bytes()
    }

    pub fn cpu_bytes(&self) -> u64 {
        self.buffer.vertex_and_index_bytes()
            + std::mem::size_of_val(self.buffer.base_vertices.as_slice()) as u64
    }
}

impl GpuResource for DetachedMesh {
    unsafe fn destroy_gpu(&mut self, rrdevice: &RRDevice) {
        self.buffer.destroy(rrdevice);

        if let Some(mut material) = self.material.take() {
            material.uniform_buffer.destroy(&rrdevice.device());
            rrdevice.release_descriptor_sets(self.material_layout, [material.descriptor_set]);
        }
    }

    fn is_destroyed(&self) -> bool {
        self.buffer.geometry_buffer.is_destroyed() && self.material.is_none()
    }
}

impl Drop for DetachedMesh {
    fn drop(&mut self) {
        if !self.is_destroyed() {
            crate::resource::warn_dropped_live(self.resource_name());
        }
    }
}
