use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;

use glam::{Mat4, Vec3};
use thyllore_math_core::has_shear;

use crate::skeleton::{Bone, BoneId, Skeleton};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkeletonEditError {
    UnknownBone(BoneId),
    DuplicateName(String),
    EmptyName,
    SingularBindPose(String),
    SingularRestPose(String),
    ParentInsideSubtree {
        bone: String,
        parent: String,
    },
    /// `parent` is `None` for the skeleton root.
    ShearedLocalPose {
        bone: String,
        parent: Option<String>,
    },
}

impl fmt::Display for SkeletonEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownBone(id) => write!(f, "bone {id} does not exist"),
            Self::DuplicateName(name) => write!(f, "bone \"{name}\" already exists"),
            Self::EmptyName => write!(f, "a bone name must not be empty"),
            Self::SingularBindPose(name) => write!(f, "bind pose of bone \"{name}\" is singular"),
            Self::SingularRestPose(name) => write!(f, "rest pose of bone \"{name}\" is singular"),
            Self::ParentInsideSubtree { bone, parent } => write!(
                f,
                "bone \"{bone}\" cannot hang under \"{parent}\", which is itself or its descendant"
            ),
            Self::ShearedLocalPose { bone, parent } => write!(
                f,
                "bone \"{bone}\" cannot hang under {}: its rest pose there is sheared, which translation, rotation and scale cannot hold",
                parent
                    .as_ref()
                    .map_or_else(|| "the skeleton root".to_string(), |name| format!("\"{name}\""))
            ),
        }
    }
}

impl std::error::Error for SkeletonEditError {}

/// Where every bone of the skeleton before an edit ended up afterwards.
#[derive(Debug, Clone, PartialEq, Eq, thyllore_history_core::HeldMemory)]
pub struct BoneRemap {
    old_to_new: Vec<Option<BoneId>>,
}

impl BoneRemap {
    pub fn identity(bone_count: usize) -> Self {
        Self {
            old_to_new: (0..bone_count as BoneId).map(Some).collect(),
        }
    }

    /// The remap of this edit followed by the edit `next` describes.
    pub fn then(&self, next: &BoneRemap) -> Self {
        Self {
            old_to_new: self
                .old_to_new
                .iter()
                .map(|new| new.and_then(|bone| next.map(bone)))
                .collect(),
        }
    }

    /// Where each of the `new_bone_count` bones after the edit came from; a bone the edit added maps to none.
    pub fn inverse(&self, new_bone_count: usize) -> Self {
        let mut new_to_old = vec![None; new_bone_count];
        for (old, new) in self.old_to_new.iter().enumerate() {
            if let Some(slot) = new.and_then(|new| new_to_old.get_mut(new as usize)) {
                *slot = Some(old as BoneId);
            }
        }
        Self {
            old_to_new: new_to_old,
        }
    }

    pub fn map(&self, old: BoneId) -> Option<BoneId> {
        self.old_to_new.get(old as usize).copied().flatten()
    }

    pub fn old_bone_count(&self) -> usize {
        self.old_to_new.len()
    }

    pub fn keeps_every_id(&self) -> bool {
        self.old_to_new
            .iter()
            .enumerate()
            .all(|(old, new)| *new == Some(old as BoneId))
    }
}

/// Result of removing a subtree: `parent` is where the subtree hung and receives its skin weights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedBones {
    pub removed: Vec<BoneId>,
    pub parent: Option<BoneId>,
    pub remap: BoneRemap,
}

/// Result of moving a bone under another parent: `parent_frame_change` takes a transform local to the old
/// parent to the same transform local to the new one, with both parents at rest.
#[derive(Debug, Clone, PartialEq)]
pub struct ReparentedBone {
    pub remap: BoneRemap,
    pub parent_frame_change: Mat4,
}

fn bind_pose(bone: &Bone) -> Result<Mat4, SkeletonEditError> {
    bone.inverse_bind_pose
        .try_inverse()
        .ok_or_else(|| SkeletonEditError::SingularBindPose(bone.name.clone()))
}

impl Skeleton {
    pub fn add_child_bone(
        &mut self,
        parent: BoneId,
        name: &str,
        local_offset: Vec3,
    ) -> Result<BoneId, SkeletonEditError> {
        if name.is_empty() {
            return Err(SkeletonEditError::EmptyName);
        }
        if self.bone_name_to_id.contains_key(name) {
            return Err(SkeletonEditError::DuplicateName(name.to_string()));
        }
        let parent_bone = self
            .get_bone(parent)
            .ok_or(SkeletonEditError::UnknownBone(parent))?;
        let parent_bind = bind_pose(parent_bone)?;

        let local_transform = Mat4::from_translation(local_offset);
        let bind = parent_bind * local_transform;
        let inverse_bind_pose = bind
            .try_inverse()
            .ok_or_else(|| SkeletonEditError::SingularBindPose(name.to_string()))?;

        let id = self.add_bone(name, Some(parent));
        let bone = self.get_bone_mut(id).expect("bone was just added");
        bone.local_transform = local_transform;
        bone.inverse_bind_pose = inverse_bind_pose;
        Ok(id)
    }

    /// Moves a bone's rest position relative to its parent; its subtree follows rigidly.
    pub fn set_bone_local_offset(
        &mut self,
        bone_id: BoneId,
        local_offset: Vec3,
    ) -> Result<(), SkeletonEditError> {
        let bone = self
            .get_bone(bone_id)
            .ok_or(SkeletonEditError::UnknownBone(bone_id))?;
        let old_bind = bind_pose(bone)?;
        let old_local_inverse = bone
            .local_transform
            .try_inverse()
            .ok_or_else(|| SkeletonEditError::SingularBindPose(bone.name.clone()))?;

        let mut new_local = bone.local_transform;
        new_local.w_axis = local_offset.extend(1.0);
        let new_bind = old_bind * old_local_inverse * new_local;
        let delta = new_bind * bone.inverse_bind_pose;

        for id in std::iter::once(bone_id).chain(self.collect_descendants(bone_id)) {
            let subtree_bone = self.get_bone_mut(id).expect("descendant ids are valid");
            let moved_bind = delta * bind_pose(subtree_bone)?;
            subtree_bone.inverse_bind_pose = moved_bind
                .try_inverse()
                .ok_or_else(|| SkeletonEditError::SingularBindPose(subtree_bone.name.clone()))?;
        }
        self.get_bone_mut(bone_id)
            .expect("checked above")
            .local_transform = new_local;
        Ok(())
    }

    /// Removes a bone together with every descendant.
    pub fn remove_bone(&mut self, bone_id: BoneId) -> Result<RemovedBones, SkeletonEditError> {
        let removed = self
            .get_bone(bone_id)
            .ok_or(SkeletonEditError::UnknownBone(bone_id))?
            .clone();
        let mut removed_ids = vec![bone_id];
        removed_ids.extend(self.collect_descendants(bone_id));

        self.detach_from_parent(bone_id, removed.parent_id);

        let mut old_to_new = Vec::with_capacity(self.bones.len());
        let mut next_id: BoneId = 0;
        for old in 0..self.bones.len() as BoneId {
            if removed_ids.contains(&old) {
                old_to_new.push(None);
            } else {
                old_to_new.push(Some(next_id));
                next_id += 1;
            }
        }
        let remap = BoneRemap { old_to_new };
        self.bones.retain(|bone| !removed_ids.contains(&bone.id));
        self.renumber_bones(&remap);

        Ok(RemovedBones {
            removed: removed_ids,
            parent: removed.parent_id.and_then(|parent| remap.map(parent)),
            remap,
        })
    }

    /// Hangs a bone with its subtree under another bone, or under the skeleton root for `None`.
    /// The rest pose in skeleton space is kept; ids change only when the parent-before-child order needs it.
    pub fn reparent_bone(
        &mut self,
        bone_id: BoneId,
        new_parent: Option<BoneId>,
    ) -> Result<ReparentedBone, SkeletonEditError> {
        let bone = self
            .get_bone(bone_id)
            .ok_or(SkeletonEditError::UnknownBone(bone_id))?;
        let old_parent = bone.parent_id;
        let parent_frame_change = self.parent_frame_change(bone_id, new_parent)?;
        let local_under_new_parent = parent_frame_change * bone.local_transform;
        if has_shear(&local_under_new_parent) && !has_shear(&bone.local_transform) {
            return Err(SkeletonEditError::ShearedLocalPose {
                bone: bone.name.clone(),
                parent: new_parent
                    .and_then(|parent_id| self.get_bone(parent_id))
                    .map(|parent| parent.name.clone()),
            });
        }

        self.detach_from_parent(bone_id, old_parent);
        match new_parent {
            Some(parent_id) => {
                let parent = self.get_bone_mut(parent_id).expect("parent was resolved");
                parent.children.push(bone_id);
            }
            None => self.root_bone_ids.push(bone_id),
        }
        let moved = self.get_bone_mut(bone_id).expect("bone was resolved");
        moved.parent_id = new_parent;
        moved.local_transform = local_under_new_parent;

        let remap = self.parent_first_order();
        self.bones
            .sort_by_key(|bone| remap.map(bone.id).expect("every bone stays mapped"));
        self.renumber_bones(&remap);
        Ok(ReparentedBone {
            remap,
            parent_frame_change,
        })
    }

    /// Takes a transform local to the bone's parent to the same transform local to `new_parent`.
    pub fn parent_frame_change(
        &self,
        bone_id: BoneId,
        new_parent: Option<BoneId>,
    ) -> Result<Mat4, SkeletonEditError> {
        let bone = self
            .get_bone(bone_id)
            .ok_or(SkeletonEditError::UnknownBone(bone_id))?;
        let old_parent_rest = bone.parent_id.map_or(Mat4::IDENTITY, |parent_id| {
            self.rest_skeleton_transform(parent_id)
        });
        let Some(parent_id) = new_parent else {
            return Ok(old_parent_rest);
        };

        let parent = self
            .get_bone(parent_id)
            .ok_or(SkeletonEditError::UnknownBone(parent_id))?;
        let is_inside_subtree =
            parent_id == bone_id || self.collect_descendants(bone_id).contains(&parent_id);
        if is_inside_subtree {
            return Err(SkeletonEditError::ParentInsideSubtree {
                bone: bone.name.clone(),
                parent: parent.name.clone(),
            });
        }

        self.rest_skeleton_transform(parent_id)
            .try_inverse()
            .map(|new_parent_inverse| new_parent_inverse * old_parent_rest)
            .ok_or_else(|| SkeletonEditError::SingularRestPose(parent.name.clone()))
    }

    /// The rest transform of a bone relative to the skeleton root: its chain of local transforms.
    fn rest_skeleton_transform(&self, bone_id: BoneId) -> Mat4 {
        let mut transform = Mat4::IDENTITY;
        let mut current = Some(bone_id);
        while let Some(bone) = current.and_then(|id| self.get_bone(id)) {
            transform = bone.local_transform * transform;
            current = bone.parent_id;
        }
        transform
    }

    /// For each bone that hangs under another parent in `other`, the change that takes a transform local to
    /// its parent here to the same transform local to its parent there; `bones_in_other` names each bone of
    /// this skeleton in `other`. Both skeletons hold the same rest pose in skeleton space.
    pub fn parent_frame_changes_to(
        &self,
        other: &Skeleton,
        bones_in_other: &BoneRemap,
    ) -> Vec<(BoneId, Mat4)> {
        let rest_of_parent = |skeleton: &Skeleton, parent: Option<BoneId>| {
            parent.map_or(Mat4::IDENTITY, |parent_id| {
                skeleton.rest_skeleton_transform(parent_id)
            })
        };

        self.bones
            .iter()
            .filter_map(|bone| {
                let parent_in_other = other.get_bone(bones_in_other.map(bone.id)?)?.parent_id;
                let parent_followed = bone
                    .parent_id
                    .map(|parent_id| bones_in_other.map(parent_id));
                if parent_followed == parent_in_other.map(Some) {
                    return None;
                }

                let other_parent_inverse = rest_of_parent(other, parent_in_other).try_inverse()?;
                Some((
                    bone.id,
                    other_parent_inverse * rest_of_parent(self, bone.parent_id),
                ))
            })
            .collect()
    }

    fn detach_from_parent(&mut self, bone_id: BoneId, parent: Option<BoneId>) {
        match parent {
            Some(parent_id) => {
                let parent = self.get_bone_mut(parent_id).expect("parent id is valid");
                parent.children.retain(|&id| id != bone_id);
            }
            None => self.root_bone_ids.retain(|&id| id != bone_id),
        }
    }

    /// Numbers every parent before its children, taking the lowest old id that is ready next.
    fn parent_first_order(&self) -> BoneRemap {
        let mut old_to_new = vec![None; self.bones.len()];
        let mut ready: BinaryHeap<Reverse<BoneId>> =
            self.root_bone_ids.iter().copied().map(Reverse).collect();
        let mut next_id: BoneId = 0;

        while let Some(Reverse(old)) = ready.pop() {
            old_to_new[old as usize] = Some(next_id);
            next_id += 1;
            ready.extend(
                self.bones[old as usize]
                    .children
                    .iter()
                    .copied()
                    .map(Reverse),
            );
        }
        BoneRemap { old_to_new }
    }

    fn renumber_bones(&mut self, remap: &BoneRemap) {
        for bone in &mut self.bones {
            bone.id = remap.map(bone.id).expect("surviving bones stay mapped");
            bone.parent_id = bone.parent_id.and_then(|parent| remap.map(parent));
            bone.children = bone
                .children
                .iter()
                .filter_map(|&child| remap.map(child))
                .collect();
            bone.children.sort_unstable();
        }
        self.root_bone_ids = self
            .root_bone_ids
            .iter()
            .filter_map(|&root| remap.map(root))
            .collect();
        self.root_bone_ids.sort_unstable();
        self.bone_name_to_id = self
            .bones
            .iter()
            .map(|bone| (bone.name.clone(), bone.id))
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bind_translation(skeleton: &Skeleton, id: BoneId) -> Vec3 {
        let bind = bind_pose(skeleton.get_bone(id).unwrap()).unwrap();
        bind.w_axis.truncate()
    }

    fn build_chain() -> Skeleton {
        let mut skeleton = Skeleton::new("test");
        let root = skeleton.add_bone("root", None);
        skeleton.get_bone_mut(root).unwrap().local_transform =
            Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0));
        skeleton.get_bone_mut(root).unwrap().inverse_bind_pose =
            Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0))
                .try_inverse()
                .unwrap();
        let middle = skeleton
            .add_child_bone(root, "middle", Vec3::new(0.0, 0.5, 0.0))
            .unwrap();
        skeleton
            .add_child_bone(middle, "tip", Vec3::new(0.0, 0.25, 0.0))
            .unwrap();
        skeleton
            .add_child_bone(root, "side", Vec3::new(1.0, 0.0, 0.0))
            .unwrap();
        skeleton
    }

    #[test]
    fn add_child_bone_places_bind_pose_under_the_parent() {
        let skeleton = build_chain();

        assert_eq!(skeleton.bone_name_to_id["middle"], 1);
        assert_eq!(skeleton.get_bone(1).unwrap().parent_id, Some(0));
        assert_eq!(skeleton.get_bone(0).unwrap().children, vec![1, 3]);
        assert!((bind_translation(&skeleton, 1) - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-6);
        assert!((bind_translation(&skeleton, 2) - Vec3::new(0.0, 1.75, 0.0)).length() < 1e-6);
    }

    #[test]
    fn add_child_bone_rejects_duplicate_and_empty_names() {
        let mut skeleton = build_chain();

        assert_eq!(
            skeleton.add_child_bone(0, "middle", Vec3::new(0.0, 0.0, 0.0)),
            Err(SkeletonEditError::DuplicateName("middle".into()))
        );
        assert_eq!(
            skeleton.add_child_bone(0, "", Vec3::new(0.0, 0.0, 0.0)),
            Err(SkeletonEditError::EmptyName)
        );
        assert_eq!(
            skeleton.add_child_bone(9, "x", Vec3::new(0.0, 0.0, 0.0)),
            Err(SkeletonEditError::UnknownBone(9))
        );
    }

    #[test]
    fn set_bone_local_offset_moves_the_subtree_rigidly() {
        let mut skeleton = build_chain();

        skeleton
            .set_bone_local_offset(1, Vec3::new(0.0, 0.5, 0.2))
            .unwrap();

        assert!((bind_translation(&skeleton, 1) - Vec3::new(0.0, 1.5, 0.2)).length() < 1e-6);
        assert!((bind_translation(&skeleton, 2) - Vec3::new(0.0, 1.75, 0.2)).length() < 1e-6);
        assert!((bind_translation(&skeleton, 3) - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-6);
        assert_eq!(
            skeleton
                .get_bone(1)
                .unwrap()
                .local_transform
                .w_axis
                .truncate(),
            Vec3::new(0.0, 0.5, 0.2)
        );
    }

    #[test]
    fn remove_bone_takes_its_subtree_and_compacts_ids() {
        let mut skeleton = build_chain();

        let removed = skeleton.remove_bone(1).unwrap();

        assert_eq!(removed.removed, vec![1, 2]);
        assert_eq!(removed.parent, Some(0));
        assert_eq!(removed.remap.map(0), Some(0));
        assert_eq!(removed.remap.map(1), None);
        assert_eq!(removed.remap.map(2), None);
        assert_eq!(removed.remap.map(3), Some(1));
        assert_eq!(skeleton.bone_count(), 2);
        assert!(!skeleton.bone_name_to_id.contains_key("tip"));
        let side = skeleton.get_bone(skeleton.bone_name_to_id["side"]).unwrap();
        assert_eq!(side.id, 1);
        assert_eq!(side.parent_id, Some(0));
        assert_eq!(skeleton.get_bone(0).unwrap().children, vec![1]);
        assert!((bind_translation(&skeleton, 1) - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-6);
    }

    #[test]
    fn remove_root_bone_empties_the_skeleton_below_it() {
        let mut skeleton = build_chain();

        let removed = skeleton.remove_bone(0).unwrap();

        assert_eq!(removed.parent, None);
        assert_eq!(removed.removed, vec![0, 1, 2, 3]);
        assert!(skeleton.bones.is_empty());
        assert!(skeleton.root_bone_ids.is_empty());
        assert!(skeleton.bone_name_to_id.is_empty());
    }

    fn rest_translation(skeleton: &Skeleton, name: &str) -> Vec3 {
        skeleton
            .rest_skeleton_transform(skeleton.bone_name_to_id[name])
            .w_axis
            .truncate()
    }

    fn parent_name<'a>(skeleton: &'a Skeleton, name: &str) -> Option<&'a str> {
        let bone = skeleton.get_bone(skeleton.bone_name_to_id[name]).unwrap();
        bone.parent_id
            .map(|parent| skeleton.get_bone(parent).unwrap().name.as_str())
    }

    fn bone_names(skeleton: &Skeleton) -> Vec<&str> {
        skeleton
            .bones
            .iter()
            .map(|bone| bone.name.as_str())
            .collect()
    }

    #[test]
    fn reparent_to_an_earlier_bone_keeps_ids_and_the_rest_pose() {
        let mut skeleton = build_chain();

        let remap = skeleton.reparent_bone(3, Some(1)).unwrap().remap;

        assert!(remap.keeps_every_id());
        assert_eq!(parent_name(&skeleton, "side"), Some("middle"));
        assert_eq!(skeleton.get_bone(0).unwrap().children, vec![1]);
        assert_eq!(skeleton.get_bone(1).unwrap().children, vec![2, 3]);
        assert!((rest_translation(&skeleton, "side") - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-6);
        assert!((bind_translation(&skeleton, 3) - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-6);
    }

    #[test]
    fn reparent_to_a_later_bone_renumbers_parents_before_children() {
        let mut skeleton = build_chain();

        let remap = skeleton.reparent_bone(1, Some(3)).unwrap().remap;

        assert_eq!(bone_names(&skeleton), ["root", "side", "middle", "tip"]);
        assert_eq!(remap.map(1), Some(2));
        assert_eq!(remap.map(2), Some(3));
        assert_eq!(remap.map(3), Some(1));
        assert_eq!(parent_name(&skeleton, "middle"), Some("side"));
        assert_eq!(parent_name(&skeleton, "tip"), Some("middle"));
        for bone in &skeleton.bones {
            assert_eq!(skeleton.bone_name_to_id[&bone.name], bone.id);
            assert!(bone.parent_id.is_none_or(|parent| parent < bone.id));
        }
        assert!((rest_translation(&skeleton, "middle") - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-6);
        assert!((rest_translation(&skeleton, "tip") - Vec3::new(0.0, 1.75, 0.0)).length() < 1e-6);
    }

    #[test]
    fn reparent_to_the_skeleton_root_makes_a_root_bone() {
        let mut skeleton = build_chain();

        skeleton.reparent_bone(1, None).unwrap();

        assert_eq!(parent_name(&skeleton, "middle"), None);
        assert_eq!(skeleton.root_bone_ids, vec![0, 1]);
        assert_eq!(skeleton.get_bone(0).unwrap().children, vec![3]);
        assert!((rest_translation(&skeleton, "middle") - Vec3::new(0.0, 1.5, 0.0)).length() < 1e-6);
    }

    #[test]
    fn reparent_that_would_shear_the_local_pose_is_rejected() {
        let mut skeleton = build_chain();
        skeleton.get_bone_mut(3).unwrap().local_transform =
            Mat4::from_scale(Vec3::new(1.0, 3.0, 1.0));
        skeleton.get_bone_mut(1).unwrap().local_transform =
            Mat4::from_rotation_z(0.5) * skeleton.get_bone(1).unwrap().local_transform;
        let before = skeleton.clone();

        assert_eq!(
            skeleton.reparent_bone(1, Some(3)),
            Err(SkeletonEditError::ShearedLocalPose {
                bone: "middle".into(),
                parent: Some("side".into())
            })
        );
        assert_eq!(bone_names(&skeleton), bone_names(&before));
        assert_eq!(parent_name(&skeleton, "middle"), Some("root"));
    }

    #[test]
    fn reparent_under_itself_or_a_descendant_is_rejected() {
        let mut skeleton = build_chain();
        let before = bone_names(&skeleton).join(",");

        assert_eq!(
            skeleton.reparent_bone(1, Some(2)),
            Err(SkeletonEditError::ParentInsideSubtree {
                bone: "middle".into(),
                parent: "tip".into()
            })
        );
        assert_eq!(
            skeleton.reparent_bone(1, Some(1)),
            Err(SkeletonEditError::ParentInsideSubtree {
                bone: "middle".into(),
                parent: "middle".into()
            })
        );
        assert_eq!(
            skeleton.reparent_bone(1, Some(9)),
            Err(SkeletonEditError::UnknownBone(9))
        );
        assert_eq!(bone_names(&skeleton).join(","), before);
        assert_eq!(parent_name(&skeleton, "middle"), Some("root"));
    }

    #[test]
    fn the_inverse_of_a_remap_leads_back_and_drops_the_bones_the_edit_added() {
        let mut skeleton = build_chain();
        let reparented = skeleton.reparent_bone(1, Some(3)).unwrap().remap;
        skeleton.add_child_bone(0, "added", Vec3::ZERO).unwrap();

        let back = reparented.inverse(skeleton.bone_count());

        for old in 0..4 {
            assert_eq!(back.map(reparented.map(old).unwrap()), Some(old));
        }
        assert_eq!(back.map(4), None);
    }

    #[test]
    fn a_remap_followed_by_another_names_the_final_ids() {
        let mut skeleton = build_chain();
        let reparented = skeleton.reparent_bone(1, Some(3)).unwrap().remap;
        let removed = skeleton.remove_bone(1).unwrap().remap;

        let both = reparented.then(&removed);

        assert_eq!(both.map(0), Some(0));
        assert_eq!(both.map(1), None);
        assert_eq!(both.map(2), None);
        assert_eq!(both.map(3), None);
    }

    #[test]
    fn remove_unknown_bone_is_rejected() {
        let mut skeleton = build_chain();
        assert_eq!(
            skeleton.remove_bone(7),
            Err(SkeletonEditError::UnknownBone(7))
        );
    }
}
