use thyllore_anim_core::SkeletonId;
use thyllore_avatar_core::humanoid::HumanoidMapping;
use thyllore_file_format_core::fbx::FbxModel;
use thyllore_vulkan_core::resource::NodeData;

/// What a model's file holds beside its meshes; the loader attaches it and it leaves with the meshes.
#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
pub struct ImportedModel {
    pub nodes: Vec<NodeData>,
    pub skeleton_ids: Vec<SkeletonId>,
    pub has_skinned_meshes: bool,
    pub imported_humanoid: Option<HumanoidMapping>,
}

/// The FBX scene a model was read from, kept for export and for writing edited skins back.
#[derive(thyllore_history_core::Unrecorded)]
#[unrecorded(derived)]
#[history(heap_bytes = ImportedFbx::heap_bytes)]
pub struct ImportedFbx {
    pub fbx_model: FbxModel,
    graphics_mesh_indices: Vec<usize>,
}

impl ImportedFbx {
    /// `graphics_mesh_indices` lists the uploaded mesh of every `fbx_data` entry, in file order.
    pub fn new(fbx_model: FbxModel, graphics_mesh_indices: Vec<usize>) -> Self {
        Self {
            fbx_model,
            graphics_mesh_indices,
        }
    }

    fn heap_bytes(&self) -> usize {
        self.fbx_model.heap_bytes()
    }

    /// Index into `fbx_data` of the graphics mesh uploaded from it, if that mesh came from this model.
    pub fn fbx_data_index(&self, graphics_mesh_index: usize) -> Option<usize> {
        let index = self
            .graphics_mesh_indices
            .iter()
            .position(|uploaded_index| *uploaded_index == graphics_mesh_index)?;

        (index < self.fbx_model.fbx_data.len()).then_some(index)
    }
}
