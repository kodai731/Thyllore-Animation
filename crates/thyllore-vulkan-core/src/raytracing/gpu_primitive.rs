use glam::Mat4;
use vulkanalia::vk;

#[derive(Clone, Debug)]
pub enum BlasGeometry<'a> {
    Triangles {
        vertex_buffer: &'a vk::Buffer,
        vertex_count: u32,
        vertex_stride: u32,
        index_buffer: &'a vk::Buffer,
        index_count: u32,
    },
    ProceduralAabb {
        aabb: vk::AabbPositionsKHR,
    },
}

impl BlasGeometry<'_> {
    pub fn procedural_aabb(min: [f32; 3], max: [f32; 3]) -> Self {
        Self::ProceduralAabb {
            aabb: vk::AabbPositionsKHR {
                min_x: min[0],
                min_y: min[1],
                min_z: min[2],
                max_x: max[0],
                max_y: max[1],
                max_z: max[2],
            },
        }
    }
}

/// The box a procedural primitive is traced in, in its own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProceduralBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// A procedural primitive whose box changed since its BLAS was built, at its place among the procedural
/// primitives of the acceleration structures.
#[derive(Clone, Debug)]
pub struct ProceduralRefit {
    pub procedural_index: usize,
    pub primitive: GpuPrimitive<'static>,
}

#[derive(Clone, Debug)]
pub struct GpuPrimitive<'a> {
    pub geometry: BlasGeometry<'a>,
    pub model: Mat4,
    pub base_color: [f32; 4],
    pub params: [f32; 4],
    /// Device address of the effect's own instance block, read by its closest hit shader; 0 when none.
    pub(crate) effect_data_address: vk::DeviceAddress,
}

impl<'a> GpuPrimitive<'a> {
    pub fn new(
        geometry: BlasGeometry<'a>,
        model: Mat4,
        base_color: [f32; 4],
        params: [f32; 4],
    ) -> Self {
        Self {
            geometry,
            model,
            base_color,
            params,
            effect_data_address: 0,
        }
    }

    /// `None` for triangles, whose shape is in their buffers.
    pub fn procedural_bounds(&self) -> Option<ProceduralBounds> {
        match &self.geometry {
            BlasGeometry::Triangles { .. } => None,
            BlasGeometry::ProceduralAabb { aabb } => Some(ProceduralBounds {
                min: [aabb.min_x, aabb.min_y, aabb.min_z],
                max: [aabb.max_x, aabb.max_y, aabb.max_z],
            }),
        }
    }

    #[inline]
    pub fn effect_data_address(&self) -> crate::types::DeviceAddress {
        self.effect_data_address
    }

    #[inline]
    pub fn set_effect_data_address(&mut self, address: crate::types::DeviceAddress) {
        self.effect_data_address = address;
    }
}
