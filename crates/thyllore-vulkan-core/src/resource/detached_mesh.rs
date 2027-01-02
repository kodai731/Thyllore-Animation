use thyllore_history_core::{HeldBytes, HeldMemory};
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
}

impl HeldMemory for DetachedMesh {
    /// Device: the vertex and index buffers, the skinning streams and palettes, and the texture image.
    fn held_bytes(&self) -> HeldBytes {
        let device_bytes = self.buffer.vertex_and_index_bytes()
            + self.buffer.skin_buffer_bytes()
            + self.buffer.image_memory_bytes;

        self.buffer.cpu_held_bytes()
            + HeldBytes {
                cpu: 0,
                gpu: device_bytes,
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use thyllore_model_core::{MeshMorph, MorphChannel, SkinData, SparseDelta};

    #[test]
    fn the_skin_and_the_morph_deltas_of_a_detached_mesh_count_as_cpu_memory() {
        let mut buffer = MeshBuffer::default();
        let skin_data = SkinData {
            bone_weights: vec![glam::Vec4::ONE; 8],
            ..SkinData::default()
        };
        let morph = MeshMorph {
            source_mesh: String::new(),
            channels: vec![MorphChannel {
                name: String::new(),
                default_weight: 0.0,
                position_deltas: vec![
                    SparseDelta {
                        vertex_index: 0,
                        delta: [0.0; 3],
                    };
                    16
                ],
                normal_deltas: Vec::new(),
            }],
        };
        let expected_cpu_bytes = Some(skin_data.clone()).held_bytes().cpu + morph.held_bytes().cpu;
        buffer.set_skin_data(Some(skin_data));
        buffer.morph = morph;

        let detached = DetachedMesh {
            mesh_index: 0,
            buffer,
            material: None,
            material_layout: vk::DescriptorSetLayout::null(),
        };

        assert!(expected_cpu_bytes > 0);
        assert_eq!(detached.held_bytes().cpu, expected_cpu_bytes);
    }

    #[test]
    fn the_texture_image_of_a_detached_mesh_counts_as_device_memory() {
        let mut buffer = MeshBuffer::default();
        buffer.vertex_data.indices = vec![0, 1, 2];
        let index_bytes = std::mem::size_of_val(buffer.vertex_data.indices.as_slice()) as u64;
        buffer.image_memory_bytes = 4096;

        let detached = DetachedMesh {
            mesh_index: 0,
            buffer,
            material: None,
            material_layout: vk::DescriptorSetLayout::null(),
        };

        assert_eq!(
            detached.held_bytes(),
            HeldBytes {
                cpu: index_bytes,
                gpu: index_bytes + 4096,
            }
        );
    }
}
