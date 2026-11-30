use crate::ecs::world::{Entity, Visibility};
use thyllore_anim_core::{BoneId, SkeletonId};

#[derive(Clone, Debug)]
pub struct BoneEntity {
    pub skeleton_id: SkeletonId,
    pub bone_id: BoneId,
}

/// Whether the bone gizmo shows the bone; derived every frame, never a user value like `Visible`.
#[derive(Clone, Debug)]
pub struct BoneGizmoVisible(pub Visibility);

impl Default for BoneGizmoVisible {
    fn default() -> Self {
        Self(Visibility::Shown)
    }
}

#[derive(Clone, Debug)]
pub struct SkeletonBoneTable {
    pub skeleton_id: SkeletonId,
    /// Carries `Skeleton::root_transform`; every root bone is its child.
    pub root: Entity,
    pub entities: Vec<Entity>,
}

impl SkeletonBoneTable {
    pub fn entity(&self, bone: BoneId) -> Option<Entity> {
        self.entities.get(bone as usize).copied()
    }
}

#[derive(Clone, Debug, Default)]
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
