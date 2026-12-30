use crate::asset::{MeshAsset, SkeletonAsset};
use crate::ecs::resource::{DetachedModelClips, MeshMasks, RemovedClip};
use crate::ecs::storage::DetachedEntity;
use crate::ecs::world::Entity;
use thyllore_anim_core::editable::SourceClipId;
use thyllore_vulkan_core::core::RRDevice;
use thyllore_vulkan_core::resource::{DetachedMesh, GpuResource};

/// Where a detached tree hung: the place of its root among the children of its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thyllore_history_core::HeldMemory)]
pub struct ParentSlot {
    pub parent: Entity,
    pub position: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thyllore_history_core::HeldMemory)]
pub struct DetachedRoot {
    pub entity: Entity,
    pub parent_slot: Option<ParentSlot>,
}

/// Entity trees taken out of the scene with everything they own, so they come back under the same
/// entity ids, mesh indices, skeleton ids and clip ids. Moved, never cloned: the assets exist once.
#[must_use]
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct DetachedEntities {
    pub roots: Vec<DetachedRoot>,
    pub entities: Vec<DetachedEntity>,
    /// Components taken off entities that stay in the scene.
    pub staying_entity_components: Vec<DetachedEntity>,
    pub meshes: Vec<(MeshAsset, DetachedMesh)>,
    /// Slots of the detached meshes whose vertices an entry rewrote and the device does not hold yet.
    pub stale_vertex_meshes: Vec<usize>,
    /// The hidden triangles an entry gave the detached meshes and the device does not hold yet.
    pub stale_hidden_masks: MeshMasks,
    pub skeletons: Vec<SkeletonAsset>,
    pub model_clips: Vec<DetachedModelClips>,
    /// The clip of a bake the user did not edit leaves with the model that baked it.
    pub bake_clips: Vec<(SourceClipId, RemovedClip)>,
    /// The clip the timeline showed, when it left with these trees.
    pub timeline_clip: Option<SourceClipId>,
}

impl DetachedEntities {
    pub fn root_entities(&self) -> Vec<Entity> {
        self.roots.iter().map(|root| root.entity).collect()
    }
}

impl GpuResource for DetachedEntities {
    unsafe fn destroy_gpu(&mut self, rrdevice: &RRDevice) {
        for (_, mesh) in self.meshes.iter_mut().rev() {
            mesh.destroy_gpu(rrdevice);
        }
    }

    fn is_destroyed(&self) -> bool {
        self.meshes.iter().all(|(_, mesh)| mesh.is_destroyed())
    }
}
