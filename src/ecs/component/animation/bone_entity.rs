use crate::ecs::world::{Entity, Visibility};
use thyllore_anim_core::{BoneId, SkeletonId};

#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct BoneEntity {
    pub skeleton_id: SkeletonId,
    pub bone_id: BoneId,
}

impl BoneEntity {
    /// The bone after a renumbering of one skeleton's bones: unchanged in any other skeleton, `None` once removed.
    pub fn renumbered_in(
        self,
        skeleton_id: SkeletonId,
        renumbered: impl Fn(BoneId) -> Option<BoneId>,
    ) -> Option<Self> {
        if self.skeleton_id != skeleton_id {
            return Some(self);
        }

        renumbered(self.bone_id).map(|bone_id| Self {
            skeleton_id,
            bone_id,
        })
    }
}

/// Whether the bone gizmo shows the bone; derived every frame, never a user value like `Visible`.
#[derive(Clone, Debug, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory)]
#[unrecorded(derived)]
pub struct BoneGizmoVisible(pub Visibility);

impl Default for BoneGizmoVisible {
    fn default() -> Self {
        Self(Visibility::Shown)
    }
}

#[derive(Clone, Debug, thyllore_history_core::HeldMemory)]
pub struct SkeletonBoneTable {
    pub skeleton_id: SkeletonId,
    /// Carries `Skeleton::root_transform`; every root bone is its child.
    pub root: Entity,
    pub entities: Vec<Entity>,
    /// The entities of the bones past the last one the skeleton has now, in bone order: a bone that
    /// takes such an id again takes its entity again.
    pub spare_entities: Vec<Entity>,
}

impl SkeletonBoneTable {
    pub fn entity(&self, bone: BoneId) -> Option<Entity> {
        self.entities.get(bone as usize).copied()
    }
}

#[derive(
    Clone, Debug, Default, thyllore_history_core::Unrecorded, thyllore_history_core::HeldMemory,
)]
#[unrecorded(derived)]
pub struct SkeletonBones {
    pub tables: Vec<SkeletonBoneTable>,
}

impl SkeletonBones {
    pub fn table(&self, skeleton_id: SkeletonId) -> Option<&SkeletonBoneTable> {
        self.tables
            .iter()
            .find(|table| table.skeleton_id == skeleton_id)
    }

    pub fn entity(&self, skeleton_id: SkeletonId, bone: BoneId) -> Option<Entity> {
        self.table(skeleton_id)?.entity(bone)
    }
}
