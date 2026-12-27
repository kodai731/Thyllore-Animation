use thyllore_vulkan_core::descriptor::{
    FrameDescriptorSet, MaterialId, MaterialManager, ObjectDescriptorSet,
};
use thyllore_vulkan_core::resource::MeshBuffer;

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct GpuDescriptors {
    pub frame_set: FrameDescriptorSet,
    pub objects: ObjectDescriptorSet,
}

impl GpuDescriptors {
    pub fn new(frame_set: FrameDescriptorSet, objects: ObjectDescriptorSet) -> Self {
        Self { frame_set, objects }
    }
}

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct MaterialRegistry {
    pub materials: MaterialManager,
    pub mesh_material_ids: Vec<MaterialId>,
}

impl MaterialRegistry {
    pub fn new(materials: MaterialManager) -> Self {
        Self {
            materials,
            mesh_material_ids: Vec::new(),
        }
    }

    pub fn get_material_id(&self, mesh_index: usize) -> Option<MaterialId> {
        self.mesh_material_ids.get(mesh_index).copied()
    }
}

pub use thyllore_anim_core::AnimationType;

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct MeshAssets {
    pub meshes: Vec<MeshBuffer>,
}

impl MeshAssets {
    pub fn new() -> Self {
        Self { meshes: Vec::new() }
    }

    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }
}
