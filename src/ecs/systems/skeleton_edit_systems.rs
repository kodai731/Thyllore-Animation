use std::any::TypeId;
use std::collections::HashSet;

use glam::{Mat4, UVec4, Vec3, Vec4};
use thyllore_model_core::{BoneRemap, SkinData, INFLUENCES_PER_VERTEX};

use crate::asset::AssetStorage;
use crate::ecs::component::{
    AvatarSetupState, Constrained, ConstraintSet, ImportedFbx, SpringBake, SpringBoneSetup,
    WithSpringBone,
};
use crate::ecs::resource::{
    BoneGizmoData, ClipLibrary, CurveEditorState, CurveEditorTarget, SkeletonSnapshot,
    SkinSnapshot, TimelineState,
};
use crate::ecs::storage::Component;
use crate::ecs::systems::avatar_setup_systems::{
    refresh_avatar_validation, skeleton_to_bone_inputs,
};
use crate::ecs::systems::humanoid_rig_systems::{
    find_model_rig, rebuild_humanoid_rig, rebuild_humanoid_rig_of_kept_bones,
};
use crate::ecs::systems::{
    copy_bone_state, find_bone_entity, find_clip_scheduler, find_skeleton_owner,
    pending_edit_change_parent_frame, rebuild_model_bone_entities, renumber_bone_state,
    restore_bone_state, take_bone_state, CarriedBoneState,
};
use crate::ecs::systems::{
    find_gesture_key, note_edit, pause_history, resume_history, without_history,
};
use crate::ecs::world::{Entity, World};
use crate::ecs::{SceneEdit, SceneEditFamily};
use thyllore_anim_core::editable::{track_change_parent_frame, ParentFrameChange, SourceClipId};
use thyllore_anim_core::{BoneId, ConstraintType, Skeleton, SkeletonId};
use thyllore_avatar_core::humanoid::HumanoidMapping;
use thyllore_exporter_core::fbx::clusters_from_skin_data;
use thyllore_history_core::{EditTarget, GestureKey, HistoryEntry};
use thyllore_vulkan_core::resource::{GraphicsResources, MeshBuffer};

fn skeleton_mut(
    assets: &mut AssetStorage,
    skeleton_id: SkeletonId,
) -> anyhow::Result<&mut Skeleton> {
    assets
        .skeletons
        .values_mut()
        .find(|asset| asset.skeleton_id == skeleton_id)
        .map(|asset| &mut asset.skeleton)
        .ok_or_else(|| anyhow::anyhow!("skeleton {skeleton_id} is not loaded"))
}

fn bone_name(skeleton: &Skeleton, bone_id: BoneId) -> anyhow::Result<String> {
    skeleton
        .get_bone(bone_id)
        .map(|bone| bone.name.clone())
        .ok_or_else(|| anyhow::anyhow!("bone {bone_id} not found"))
}

/// One side of a skeleton edit: the skeleton with what its model holds for it, and what the user
/// left on its bones (selection, expansion, pending edits), which a bone the other side lacks loses.
#[derive(Debug, thyllore_history_core::HeldMemory)]
struct SkeletonRevision {
    snapshot: SkeletonSnapshot,
    bone_state: CarriedBoneState,
}

fn capture_skeleton_revision(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) -> Option<SkeletonRevision> {
    let snapshot = capture_skeleton_snapshot(world, assets, graphics, skeleton_id)?;
    let bone_state = copy_bone_state(world).of_bones(|bone| bone.skeleton_id == skeleton_id);

    Some(SkeletonRevision {
        snapshot,
        bone_state,
    })
}

/// Restores the snapshot, then gives the bones the scene did not hold the state the revision kept for them.
fn restore_skeleton_revision(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    revision: SkeletonRevision,
    bones_in_revision: &BoneRemap,
) {
    let bones_the_scene_held: HashSet<BoneId> = (0..bones_in_revision.old_bone_count())
        .filter_map(|bone_id| bones_in_revision.map(bone_id as BoneId))
        .collect();

    restore_skeleton_snapshot(
        world,
        assets,
        graphics,
        revision.snapshot,
        bones_in_revision,
    );

    let state_of_returned_bones = revision
        .bone_state
        .of_bones(|bone| !bones_the_scene_held.contains(&bone.bone_id));
    restore_bone_state(world, state_of_returned_bones);
}

/// A skeleton edit in progress: the state before it and where its steps have moved every bone so far.
pub(crate) struct SkeletonEdit {
    skeleton_id: SkeletonId,
    before: SkeletonRevision,
    remap: BoneRemap,
    gesture: Option<GestureKey>,
}

pub(crate) fn begin_skeleton_edit(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) -> anyhow::Result<SkeletonEdit> {
    pause_history(world);
    let before = capture_skeleton_revision(world, assets, graphics, skeleton_id)
        .ok_or_else(|| anyhow::anyhow!("skeleton {skeleton_id} is not loaded"))?;
    let remap = BoneRemap::identity(before.snapshot.skeleton.bone_count());

    Ok(SkeletonEdit {
        skeleton_id,
        before,
        remap,
        gesture: None,
    })
}

pub(crate) fn record_skeleton_edit(
    world: &mut World,
    assets: &AssetStorage,
    edit: SkeletonEdit,
    description: &'static str,
) {
    let Some(skeleton) = assets.get_skeleton_by_skeleton_id(edit.skeleton_id) else {
        return;
    };
    let bones_before_edit = edit.remap.inverse(skeleton.bone_count());

    note_edit(
        world,
        RecordedSkeletonEdit {
            other: edit.before,
            bones_in_other: bones_before_edit,
            description,
            gesture: edit.gesture,
        },
    );
    resume_history(world);
}

/// A finished skeleton edit: holds the skeleton on the other side of the edit.
#[derive(Debug, thyllore_history_core::HeldMemory)]
pub struct RecordedSkeletonEdit {
    other: SkeletonRevision,
    /// Where each bone of the skeleton in the scene is in `other`.
    bones_in_other: BoneRemap,
    description: &'static str,
    gesture: Option<GestureKey>,
}

impl RecordedSkeletonEdit {
    pub fn skeleton_id(&self) -> SkeletonId {
        self.other.snapshot.skeleton_id
    }
}

impl HistoryEntry<SceneEditFamily> for RecordedSkeletonEdit {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &SceneEdit) -> anyhow::Result<()> {
        anyhow::ensure!(
            scene
                .assets
                .get_skeleton_by_skeleton_id(self.skeleton_id())
                .is_some(),
            "skeleton {} is not loaded",
            self.skeleton_id()
        );
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> anyhow::Result<()> {
        let skeleton_id = self.skeleton_id();
        let current =
            capture_skeleton_revision(scene.world, scene.assets, scene.graphics, skeleton_id)
                .ok_or_else(|| anyhow::anyhow!("skeleton {skeleton_id} is not loaded"))?;
        let bones_in_current = self
            .bones_in_other
            .inverse(self.other.snapshot.skeleton.bone_count());

        let other = std::mem::replace(&mut self.other, current);
        let bones_in_other = std::mem::replace(&mut self.bones_in_other, bones_in_current);
        restore_skeleton_revision(
            scene.world,
            scene.assets,
            scene.graphics,
            other,
            &bones_in_other,
        );
        Ok(())
    }

    fn gesture(&self) -> Option<&GestureKey> {
        self.gesture.as_ref()
    }
}

/// Puts back the state the edit started from, for an edit that failed after some of its steps.
pub(crate) fn revert_skeleton_edit(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: SkeletonEdit,
) {
    let bone_count = assets
        .get_skeleton_by_skeleton_id(edit.skeleton_id)
        .map_or(0, |skeleton| skeleton.bone_count());
    let bones_before_edit = edit.remap.inverse(bone_count);

    restore_skeleton_revision(world, assets, graphics, edit.before, &bones_before_edit);
}

pub fn add_skeleton_bone(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
    parent: BoneId,
    name: &str,
    local_offset: Vec3,
) -> anyhow::Result<BoneId> {
    let edit = begin_skeleton_edit(world, assets, graphics, skeleton_id)?;

    let skeleton = skeleton_mut(assets, skeleton_id)?;
    let parent_name = bone_name(skeleton, parent)?;
    let bone_id = skeleton.add_child_bone(parent, name, local_offset)?;

    refresh_after_skeleton_edit(world, assets, graphics, skeleton_id);
    record_skeleton_edit(world, assets, edit, "Add bone");
    msg_info!("Added bone \"{}\" under \"{}\"", name, parent_name);
    Ok(bone_id)
}

pub fn set_skeleton_bone_offset(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
    bone_id: BoneId,
    local_offset: Vec3,
) -> anyhow::Result<()> {
    let rest_before = copy_subtree_rest(skeleton_mut(assets, skeleton_id)?, bone_id);

    without_history(world, |world| -> anyhow::Result<()> {
        skeleton_mut(assets, skeleton_id)?.set_bone_local_offset(bone_id, local_offset)?;
        refresh_after_bone_offset_edit(world, assets, graphics, skeleton_id);
        Ok(())
    })?;

    let gesture = find_gesture_key(world, bone_offset_target(skeleton_id, bone_id));
    note_edit(
        world,
        RecordedBoneOffset {
            skeleton_id,
            other: rest_before,
            gesture,
        },
    );
    Ok(())
}

/// The rest transforms of one bone, which an offset edit of it or of an ancestor rewrites.
#[derive(Debug, thyllore_history_core::HeldMemory)]
struct BoneRest {
    bone_id: BoneId,
    local_transform: Mat4,
    inverse_bind_pose: Mat4,
}

fn copy_subtree_rest(skeleton: &Skeleton, bone_id: BoneId) -> Vec<BoneRest> {
    std::iter::once(bone_id)
        .chain(skeleton.collect_descendants(bone_id))
        .filter_map(|id| skeleton.get_bone(id))
        .map(|bone| BoneRest {
            bone_id: bone.id,
            local_transform: bone.local_transform,
            inverse_bind_pose: bone.inverse_bind_pose,
        })
        .collect()
}

/// A moved bone: holds the rest transforms its subtree has on the other side of the edit. An offset
/// changes no bone id, skin weight or clip, so the entry holds nothing else of the skeleton.
#[derive(Debug, thyllore_history_core::HeldMemory)]
struct RecordedBoneOffset {
    skeleton_id: SkeletonId,
    other: Vec<BoneRest>,
    gesture: Option<GestureKey>,
}

impl HistoryEntry<SceneEditFamily> for RecordedBoneOffset {
    fn description(&self) -> &'static str {
        "Move bone"
    }

    fn check(&self, scene: &SceneEdit) -> anyhow::Result<()> {
        let skeleton = scene
            .assets
            .get_skeleton_by_skeleton_id(self.skeleton_id)
            .ok_or_else(|| anyhow::anyhow!("skeleton {} is not loaded", self.skeleton_id))?;

        for rest in &self.other {
            anyhow::ensure!(
                skeleton.get_bone(rest.bone_id).is_some(),
                "bone {} not found",
                rest.bone_id
            );
        }
        Ok(())
    }

    fn swap(&mut self, scene: &mut SceneEdit) -> anyhow::Result<()> {
        let skeleton = skeleton_mut(scene.assets, self.skeleton_id)?;

        for rest in &mut self.other {
            let bone = skeleton
                .get_bone_mut(rest.bone_id)
                .ok_or_else(|| anyhow::anyhow!("bone {} not found", rest.bone_id))?;
            std::mem::swap(&mut bone.local_transform, &mut rest.local_transform);
            std::mem::swap(&mut bone.inverse_bind_pose, &mut rest.inverse_bind_pose);
        }

        refresh_after_bone_offset_edit(scene.world, scene.assets, scene.graphics, self.skeleton_id);
        Ok(())
    }

    fn gesture(&self) -> Option<&GestureKey> {
        self.gesture.as_ref()
    }
}

fn bone_offset_target(skeleton_id: SkeletonId, bone_id: BoneId) -> EditTarget {
    EditTarget {
        owner: (u64::from(skeleton_id) << u32::BITS) | u64::from(bone_id),
        kind: TypeId::of::<Skeleton>(),
    }
}

/// Removes each bone with its subtree as one edit; `bones` are ids of the skeleton before the edit.
pub fn remove_skeleton_bones(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    skeleton_id: SkeletonId,
    bones: &[BoneId],
) -> anyhow::Result<()> {
    let mut edit = begin_skeleton_edit(world, assets, graphics, skeleton_id)?;

    let removal = remove_bone_subtrees(world, assets, graphics, &mut edit, bones);
    if let Err(error) = removal {
        revert_skeleton_edit(world, assets, graphics, edit);
        return Err(error);
    }

    refresh_after_skeleton_edit(world, assets, graphics, skeleton_id);
    record_skeleton_edit(world, assets, edit, "Remove bone");
    Ok(())
}

fn remove_bone_subtrees(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &mut SkeletonEdit,
    bones: &[BoneId],
) -> anyhow::Result<()> {
    for &bone in bones {
        let Some(bone_id) = edit.remap.map(bone) else {
            continue;
        };
        let name = bone_name(skeleton_mut(assets, edit.skeleton_id)?, bone_id)?;
        let removed_count = remove_bone_subtree(world, assets, graphics, edit, bone_id)?;

        msg_info!(
            "Removed bone \"{}\" and {} descendants",
            name,
            removed_count - 1
        );
    }
    Ok(())
}

/// Hangs each bone with its subtree under another bone of the skeleton, or under the skeleton root for
/// `None`, as one edit; `bones` and `parent` are ids of the skeleton before the edit.
pub fn reparent_skeleton_bones(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    skeleton_id: SkeletonId,
    bones: &[BoneId],
    parent: Option<BoneId>,
) -> anyhow::Result<()> {
    let mut edit = begin_skeleton_edit(world, assets, graphics, skeleton_id)?;

    let reparenting = reparent_bones(world, assets, graphics, &mut edit, bones, parent);
    if let Err(error) = reparenting {
        revert_skeleton_edit(world, assets, graphics, edit);
        return Err(error);
    }

    refresh_after_skeleton_edit(world, assets, graphics, skeleton_id);
    record_skeleton_edit(world, assets, edit, "Reparent bone");
    Ok(())
}

fn reparent_bones(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &mut SkeletonEdit,
    bones: &[BoneId],
    parent: Option<BoneId>,
) -> anyhow::Result<()> {
    let moved_bone = |edit: &SkeletonEdit, bone: BoneId| {
        edit.remap
            .map(bone)
            .ok_or_else(|| anyhow::anyhow!("bone {bone} not found"))
    };

    for &bone in bones {
        let bone_id = moved_bone(edit, bone)?;
        let parent_id = parent.map(|parent| moved_bone(edit, parent)).transpose()?;

        let skeleton = skeleton_mut(assets, edit.skeleton_id)?;
        let name = bone_name(skeleton, bone_id)?;
        let parent_name = parent_id
            .map(|parent_id| bone_name(skeleton, parent_id))
            .transpose()?;
        let parent_frame_change = skeleton.parent_frame_change(bone_id, parent_id)?;
        let bone_before_edit = SkeletonBone {
            skeleton_id: edit.skeleton_id,
            bone_id: bone,
        };
        let key_change =
            keyed_parent_frame_change(world, bone_before_edit, bone_id, &parent_frame_change)?;
        let reparented = skeleton.reparent_bone(bone_id, parent_id)?;

        if let Some(key_change) = key_change {
            rekey_bone_under_new_parent(world, edit.skeleton_id, bone_id, &key_change);
        }
        if let Some(bone_entity) = find_bone_entity(world, edit.skeleton_id, bone_id) {
            pending_edit_change_parent_frame(world, bone_entity, &reparented.parent_frame_change);
        }
        apply_bone_remap(world, graphics, edit, &reparented.remap);
        msg_info!(
            "Moved bone \"{}\" under {}",
            name,
            parent_name.as_deref().unwrap_or("the skeleton root")
        );
    }
    Ok(())
}

/// A humanoid role bone is keyed in the standard space, which the rig rebuilt after the edit maps onto the
/// new parent; every other track holds transforms local to the parent. The rig names bones by their ids
/// before the edit.
fn is_keyed_in_standard_space(world: &World, bone_before_edit: SkeletonBone) -> bool {
    let rig = find_skeleton_owner(world, bone_before_edit.skeleton_id)
        .and_then(|model_entity| find_model_rig(world, model_entity));

    rig.is_some_and(|rig| {
        rig.mapping
            .by_role
            .values()
            .any(|&bone_index| bone_index as BoneId == bone_before_edit.bone_id)
    })
}

struct SkeletonBone {
    skeleton_id: SkeletonId,
    bone_id: BoneId,
}

fn clips_keying_bone(
    world: &World,
    clips: &ClipLibrary,
    skeleton_id: SkeletonId,
    bone_id: BoneId,
) -> Vec<SourceClipId> {
    let owner = find_skeleton_owner(world, skeleton_id);

    clip_ids_keyed_on_bones_of(world, clips, owner)
        .into_iter()
        .filter(|&id| {
            clips
                .get(id)
                .is_some_and(|clip| clip.tracks.contains_key(&bone_id))
        })
        .collect()
}

/// The change the keys of a bone must follow under its new parent, or `None` when no key is local to the
/// parent; fails before the skeleton is touched when the keys cannot follow.
fn keyed_parent_frame_change(
    world: &World,
    bone_before_edit: SkeletonBone,
    bone_id: BoneId,
    parent_frame_change: &Mat4,
) -> anyhow::Result<Option<ParentFrameChange>> {
    let keying_clips = clips_keying_bone(
        world,
        &world.resource::<ClipLibrary>(),
        bone_before_edit.skeleton_id,
        bone_id,
    );
    if keying_clips.is_empty() || is_keyed_in_standard_space(world, bone_before_edit) {
        return Ok(None);
    }

    ParentFrameChange::from_matrix(parent_frame_change)
        .map(Some)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "bone {bone_id} is keyed, and its keys cannot follow a parent whose rest pose is sheared or unevenly scaled"
            )
        })
}

/// Keeps the keyed motion of a moved bone: its keys in every clip of its model follow the change of parent frame.
fn rekey_bone_under_new_parent(
    world: &mut World,
    skeleton_id: SkeletonId,
    bone_id: BoneId,
    change: &ParentFrameChange,
) {
    let mut clips = world.resource_mut::<ClipLibrary>();

    for id in clips_keying_bone(world, &clips, skeleton_id, bone_id) {
        let track = clips
            .rebind_mut(id)
            .and_then(|clip| clip.tracks.get_mut(&bone_id));
        if let Some(track) = track {
            track_change_parent_frame(track, change);
        }
    }
}

fn apply_bone_remap(
    world: &mut World,
    graphics: &mut GraphicsResources,
    edit: &mut SkeletonEdit,
    remap: &BoneRemap,
) {
    edit.remap = edit.remap.then(remap);
    if remap.keeps_every_id() {
        return;
    }

    for mesh in graphics.meshes.iter_mut() {
        if let Some(skin) = edit_skin_of_skeleton(mesh, edit.skeleton_id) {
            renumber_skin_bones(skin, remap);
        }
    }
    remap_bone_references(world, edit.skeleton_id, remap);
}

fn edit_skin_of_skeleton(mesh: &mut MeshBuffer, skeleton_id: SkeletonId) -> Option<&mut SkinData> {
    let is_skinned_by_skeleton = mesh
        .skin_data()
        .is_some_and(|skin| skin.skeleton_id == skeleton_id);
    if !is_skinned_by_skeleton {
        return None;
    }

    mesh.edit_skin_data()
}

/// Removes a bone with its descendants, folds their skin weights into the parent and renumbers every
/// bone reference in the world; returns the number of bones removed. The caller refreshes and records.
pub(crate) fn remove_bone_subtree(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    edit: &mut SkeletonEdit,
    bone_id: BoneId,
) -> anyhow::Result<usize> {
    let skeleton = skeleton_mut(assets, edit.skeleton_id)?;
    let removed = skeleton.remove_bone(bone_id)?;

    for mesh in graphics.meshes.iter_mut() {
        if let Some(skin) = edit_skin_of_skeleton(mesh, edit.skeleton_id) {
            merge_removed_bone_weights(skin, &removed.removed, removed.parent, &removed.remap);
        }
    }
    remap_bone_references(world, edit.skeleton_id, &removed.remap);
    edit.remap = edit.remap.then(&removed.remap);
    Ok(removed.removed.len())
}

/// The state a skeleton edit can touch, or `None` when no skeleton is loaded.
fn capture_skeleton_snapshot(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) -> Option<SkeletonSnapshot> {
    let skeleton = assets.get_skeleton_by_skeleton_id(skeleton_id)?;

    let skins = graphics
        .meshes
        .iter()
        .enumerate()
        .filter_map(|(mesh_index, mesh)| {
            let skin = mesh.skin_data().filter(|s| s.skeleton_id == skeleton_id)?;
            Some(SkinSnapshot {
                mesh_index,
                bone_indices: skin.bone_indices.clone(),
                bone_weights: skin.bone_weights.clone(),
            })
        })
        .collect();
    let owner = find_skeleton_owner(world, skeleton_id);
    let clips = world.resource::<ClipLibrary>();
    let clip_tracks = clip_ids_keyed_on_bones_of(world, &clips, owner)
        .into_iter()
        .filter_map(|id| Some((id, clips.get(id)?.tracks.clone())))
        .collect();
    let humanoid_mapping = owner
        .and_then(|owner| world.get_component::<AvatarSetupState>(owner))
        .map(|state| state.mapping.clone())
        .unwrap_or_default();

    Some(SkeletonSnapshot {
        skeleton_id,
        skeleton: skeleton.clone(),
        skins,
        humanoid_mapping,
        spring_setup: owner
            .and_then(|owner| world.get_component::<SpringBoneSetup>(owner))
            .cloned(),
        constraint_set: owner
            .and_then(|owner| world.get_component::<ConstraintSet>(owner))
            .cloned(),
        clip_tracks,
    })
}

/// The clips whose tracks name bones of `owner`'s skeleton: those it brought or plays, and those no model does.
fn clip_ids_keyed_on_bones_of(
    world: &World,
    clips: &ClipLibrary,
    owner: Option<Entity>,
) -> Vec<SourceClipId> {
    clips
        .all_clip_ids()
        .copied()
        .filter(|id| {
            clips
                .model_clip_owner(*id)
                .or_else(|| find_clip_scheduler(world, *id))
                .is_none_or(|clip_model| Some(clip_model) == owner)
        })
        .collect()
}

/// Writes a snapshot back over the skeleton, its skin weights and every bone reference, then refreshes.
/// `bones_in_snapshot` tells where each bone of the current skeleton is in the snapshot's, for the editor state.
pub fn restore_skeleton_snapshot(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
    snapshot: SkeletonSnapshot,
    bones_in_snapshot: &BoneRemap,
) {
    let skeleton_id = snapshot.skeleton_id;
    let Ok(skeleton) = skeleton_mut(assets, skeleton_id) else {
        msg_error!("Cannot restore a skeleton snapshot: skeleton {skeleton_id} is not loaded");
        return;
    };
    let parent_frame_changes =
        skeleton.parent_frame_changes_to(&snapshot.skeleton, bones_in_snapshot);
    *skeleton = snapshot.skeleton;

    for (bone_id, parent_frame_change) in parent_frame_changes {
        if let Some(bone_entity) = find_bone_entity(world, skeleton_id, bone_id) {
            pending_edit_change_parent_frame(world, bone_entity, &parent_frame_change);
        }
    }

    for skin_snapshot in snapshot.skins {
        let Some(skin) = graphics
            .meshes
            .get_mut(skin_snapshot.mesh_index)
            .and_then(|mesh| edit_skin_of_skeleton(mesh, skeleton_id))
        else {
            msg_error!(
                "Skeleton snapshot names graphics mesh {} which has no skin for this skeleton",
                skin_snapshot.mesh_index
            );
            continue;
        };
        restore_skin_weights(skin, &skin_snapshot);
    }
    if let Some(owner) = find_skeleton_owner(world, skeleton_id) {
        restore_owned_component::<SpringBoneSetup, WithSpringBone>(
            world,
            owner,
            snapshot.spring_setup,
        );
        restore_owned_component::<ConstraintSet, Constrained>(
            world,
            owner,
            snapshot.constraint_set,
        );
        restore_humanoid_mapping(world, owner, snapshot.humanoid_mapping);
        remap_spring_bake(world, owner, bones_in_snapshot);
    }
    {
        let mut clips = world.resource_mut::<ClipLibrary>();
        for (id, tracks) in snapshot.clip_tracks {
            if let Some(clip) = clips.rebind_mut(id) {
                clip.tracks = tracks;
            }
        }
    }
    remap_displayed_bone_state(world, skeleton_id, bones_in_snapshot);

    let bone_state =
        take_bone_state(world).renumbered_in(skeleton_id, |bone| bones_in_snapshot.map(bone));
    refresh_after_skeleton_edit(world, assets, graphics, skeleton_id);
    restore_bone_state(world, bone_state);
}

/// Makes the set of entities carrying `T` (and its marker `M`) equal to the snapshot's: entities the
/// snapshot does not name lose the component, since an edit may have created it.
fn restore_humanoid_mapping(world: &mut World, owner: Entity, mapping: HumanoidMapping) {
    if let Some(state) = world.get_component_mut::<AvatarSetupState>(owner) {
        state.mapping = mapping;
    }
}

/// Puts back the component a snapshot holds for `owner` with its marker; without one, both leave.
fn restore_owned_component<T: Component, M: Component + Default>(
    world: &mut World,
    owner: Entity,
    snapshot: Option<T>,
) {
    match snapshot {
        Some(component) => {
            world.insert_component(owner, component);
            world.insert_component(owner, M::default());
        }
        None => {
            world.remove_component::<T>(owner);
            world.remove_component::<M>(owner);
        }
    }
}

pub(super) fn restore_skin_weights(skin: &mut SkinData, snapshot: &SkinSnapshot) {
    if snapshot.bone_indices.len() != skin.bone_indices.len() {
        msg_error!(
            "Skeleton snapshot has {} skinned vertices for mesh {}, the mesh has {}",
            snapshot.bone_indices.len(),
            snapshot.mesh_index,
            skin.bone_indices.len()
        );
        return;
    }
    skin.bone_indices.clone_from(&snapshot.bone_indices);
    skin.bone_weights.clone_from(&snapshot.bone_weights);
}

pub(super) fn renumber_skin_bones(skin: &mut SkinData, remap: &BoneRemap) {
    for (indices, weights) in skin.bone_indices.iter_mut().zip(&skin.bone_weights) {
        for slot in (0..INFLUENCES_PER_VERTEX).filter(|&slot| weights[slot] > 0.0) {
            if let Some(renumbered) = remap.map(indices[slot]) {
                indices[slot] = renumbered;
            }
        }
    }
}

/// Gives the removed subtree's weight to the parent it hung from and renumbers the surviving bones.
pub(super) fn merge_removed_bone_weights(
    skin: &mut SkinData,
    removed: &[BoneId],
    parent: Option<BoneId>,
    remap: &BoneRemap,
) {
    for (indices, weights) in skin.bone_indices.iter_mut().zip(&mut skin.bone_weights) {
        let mut influences: Vec<(BoneId, f32)> = (0..INFLUENCES_PER_VERTEX)
            .map(|slot| (indices[slot], weights[slot]))
            .filter(|(_, weight)| *weight > 0.0)
            .filter_map(|(bone, weight)| match (removed.contains(&bone), parent) {
                (false, _) => remap.map(bone).map(|new| (new, weight)),
                (true, Some(parent)) => Some((parent, weight)),
                (true, None) => None,
            })
            .collect();
        merge_duplicate_influences(&mut influences);
        normalize_influences(&mut influences);

        *indices = UVec4::new(0, 0, 0, 0);
        *weights = Vec4::new(0.0, 0.0, 0.0, 0.0);
        for (slot, (bone, weight)) in influences.into_iter().take(4).enumerate() {
            indices[slot] = bone;
            weights[slot] = weight;
        }
    }
}

fn merge_duplicate_influences(influences: &mut Vec<(BoneId, f32)>) {
    influences.sort_by_key(|(bone, _)| *bone);
    influences.dedup_by(|later, earlier| {
        if later.0 == earlier.0 {
            earlier.1 += later.1;
            true
        } else {
            false
        }
    });
    influences.sort_by(|a, b| b.1.total_cmp(&a.1));
}

fn normalize_influences(influences: &mut [(BoneId, f32)]) {
    let total: f32 = influences.iter().map(|(_, weight)| weight).sum();
    if total > 0.0 {
        for influence in influences.iter_mut() {
            influence.1 /= total;
        }
    }
}

fn remap_bone_references(world: &mut World, skeleton_id: SkeletonId, remap: &BoneRemap) {
    let owner = find_skeleton_owner(world, skeleton_id);
    if let Some(owner) = owner {
        remap_owned_bone_references(world, owner, remap);
    }

    let mut clips = world.resource_mut::<ClipLibrary>();
    for id in clip_ids_keyed_on_bones_of(world, &clips, owner) {
        let Some(clip) = clips.rebind_mut(id) else {
            continue;
        };
        let tracks = std::mem::take(&mut clip.tracks);
        clip.tracks = tracks
            .into_iter()
            .filter_map(|(bone, mut track)| {
                let new = remap.map(bone)?;
                track.bone_id = new;
                Some((new, track))
            })
            .collect();
    }
    drop(clips);

    renumber_bone_state(world, skeleton_id, |bone| remap.map(bone));
    remap_displayed_bone_state(world, skeleton_id, remap);
}

/// The bone references the model that owns the skeleton carries follow the renumbering.
fn remap_owned_bone_references(world: &mut World, owner: Entity, remap: &BoneRemap) {
    if let Some(setup) = world.get_component_mut::<SpringBoneSetup>(owner) {
        remap_spring_setup(setup, remap);
    }
    if let Some(constraints) = world.get_component_mut::<ConstraintSet>(owner) {
        constraints
            .constraints
            .retain_mut(|entry| remap_constraint(&mut entry.constraint, remap));
    }
    if let Some(state) = world.get_component_mut::<AvatarSetupState>(owner) {
        remap_humanoid_mapping(state, remap);
    }
    remap_spring_bake(world, owner, remap);
}

fn remap_spring_bake(world: &mut World, owner: Entity, remap: &BoneRemap) {
    let Some(bake) = world.get_component_mut::<SpringBake>(owner) else {
        return;
    };

    bake.baked_bone_ids = bake
        .baked_bone_ids
        .iter()
        .filter_map(|&bone| remap.map(bone))
        .collect();
}

/// Follows the humanoid roles to their renumbered bones; a role whose bone was removed is dropped and reported.
fn remap_humanoid_mapping(state: &mut AvatarSetupState, remap: &BoneRemap) {
    let mut lost_roles = Vec::new();
    state.mapping.by_role = state
        .mapping
        .by_role
        .iter()
        .filter_map(|(&role, &bone)| match remap.map(bone as BoneId) {
            Some(new_bone) => Some((role, new_bone as usize)),
            None => {
                lost_roles.push(role.unity_name());
                None
            }
        })
        .collect();
    if !lost_roles.is_empty() {
        msg_warn!(
            "Skeleton edit removed the bones of humanoid roles: {}",
            lost_roles.join(", ")
        );
    }
}

fn remap_spring_setup(setup: &mut SpringBoneSetup, remap: &BoneRemap) {
    for chain in &mut setup.chains {
        chain
            .joints
            .retain_mut(|joint| match remap.map(joint.bone_id) {
                Some(new) => {
                    joint.bone_id = new;
                    true
                }
                None => false,
            });
        chain.center_bone_id = chain.center_bone_id.and_then(|bone| remap.map(bone));
        chain.tail_bone_id = chain.tail_bone_id.and_then(|bone| remap.map(bone));
    }
    setup.chains.retain(|chain| !chain.joints.is_empty());
    setup
        .colliders
        .retain_mut(|collider| match remap.map(collider.bone_id) {
            Some(new) => {
                collider.bone_id = new;
                true
            }
            None => false,
        });
    let collider_ids: Vec<_> = setup.colliders.iter().map(|c| c.id).collect();
    for group in &mut setup.collider_groups {
        group.collider_ids.retain(|id| collider_ids.contains(id));
    }
}

/// Renumbers every bone a constraint names; a constraint that loses a bone is dropped.
fn remap_constraint(constraint: &mut ConstraintType, remap: &BoneRemap) -> bool {
    let map = |bone: &mut BoneId| -> bool {
        match remap.map(*bone) {
            Some(new) => {
                *bone = new;
                true
            }
            None => false,
        }
    };
    let map_optional = |bone: &mut Option<BoneId>| -> bool {
        match bone {
            Some(id) => map(id),
            None => true,
        }
    };
    match constraint {
        ConstraintType::Ik(data) => {
            map(&mut data.target_bone)
                && map(&mut data.effector_bone)
                && map_optional(&mut data.pole_target)
        }
        ConstraintType::Aim(data) => {
            map(&mut data.source_bone)
                && map(&mut data.target_bone)
                && map_optional(&mut data.up_target)
        }
        ConstraintType::Parent(data) => {
            map(&mut data.constrained_bone)
                && data.sources.iter_mut().all(|(source, _)| map(source))
        }
        ConstraintType::Position(data) => {
            map(&mut data.constrained_bone) && map(&mut data.target_bone)
        }
        ConstraintType::Rotation(data) => {
            map(&mut data.constrained_bone) && map(&mut data.target_bone)
        }
        ConstraintType::Scale(data) => {
            map(&mut data.constrained_bone) && map(&mut data.target_bone)
        }
    }
}

fn names_displayed_bones(world: &World, skeleton_id: SkeletonId) -> bool {
    world
        .get_resource::<BoneGizmoData>()
        .and_then(|bone_gizmo| bone_gizmo.cached_skeleton_id)
        .is_none_or(|displayed| displayed == skeleton_id)
}

/// Follows the bones of one skeleton through `remap` in the timeline and curve state, which name bones of
/// the displayed skeleton only.
fn remap_displayed_bone_state(world: &mut World, skeleton_id: SkeletonId, remap: &BoneRemap) {
    if !names_displayed_bones(world, skeleton_id) {
        return;
    }

    if let Some(mut timeline) = world.get_resource_mut::<TimelineState>() {
        timeline.expanded_tracks = timeline
            .expanded_tracks
            .iter()
            .filter_map(|&b| remap.map(b))
            .collect();
    }
    if let Some(mut curve) = world.get_resource_mut::<CurveEditorState>() {
        if let Some(CurveEditorTarget::Bone(bone)) = curve.selected_target {
            curve.selected_target = remap.map(bone).map(CurveEditorTarget::Bone);
        }
    }
}

/// Rebuilds what the skeleton's model derives from it: spring state, bone entities, setup bone list, FBX clusters.
pub fn refresh_after_skeleton_edit(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) {
    if let Some(model_entity) = refresh_skeleton_mirrors(world, assets, graphics, skeleton_id) {
        rebuild_humanoid_rig(world, assets, model_entity);
    }
}

/// An offset keeps every bone id and name, so the clips bound to the bones are left as they are.
fn refresh_after_bone_offset_edit(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) {
    if let Some(model_entity) = refresh_skeleton_mirrors(world, assets, graphics, skeleton_id) {
        rebuild_humanoid_rig_of_kept_bones(world, assets, model_entity);
    }
}

/// Brings what mirrors the skeleton asset up to date and returns the model that owns the skeleton.
fn refresh_skeleton_mirrors(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) -> Option<Entity> {
    let model_entity = find_skeleton_owner(world, skeleton_id)?;
    let skeleton = assets.get_skeleton_by_skeleton_id(skeleton_id)?;

    rebuild_model_bone_entities(world, assets, model_entity);
    sync_fbx_clusters(world, assets, graphics, skeleton_id);
    refresh_setup_bone_list(world, model_entity, skeleton);

    Some(model_entity)
}

fn refresh_setup_bone_list(world: &mut World, model_entity: Entity, skeleton: &Skeleton) {
    let Some(state) = world.get_component_mut::<AvatarSetupState>(model_entity) else {
        return;
    };
    state.bones = skeleton_to_bone_inputs(skeleton);
    refresh_avatar_validation(state);
    report_humanoid_rig_issues(state);
}

/// A skeleton edit must leave a mapped humanoid rig intact; every issue the validation finds is logged.
fn report_humanoid_rig_issues(state: &AvatarSetupState) {
    if state.mapping.by_role.is_empty() {
        return;
    }
    for issue in &state.issues {
        msg_warn!("Humanoid rig after the skeleton edit: {}", issue);
    }
    for warning in &state.geometry_warnings {
        msg_warn!("Humanoid rig after the skeleton edit: {:?}", warning);
    }
}

fn sync_fbx_clusters(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) {
    let Some(skeleton) = assets.get_skeleton_by_skeleton_id(skeleton_id) else {
        return;
    };
    let Some(model_entity) = find_skeleton_owner(world, skeleton_id) else {
        return;
    };
    let Some(imported_fbx) = world.get_component_mut::<ImportedFbx>(model_entity) else {
        return;
    };

    for (mesh_index, mesh) in graphics.meshes.iter().enumerate() {
        let Some(skin) = mesh.skin_data().filter(|s| s.skeleton_id == skeleton_id) else {
            continue;
        };
        let Some(fbx_data_index) = imported_fbx.fbx_data_index(mesh_index) else {
            msg_error!(
                "graphics mesh {} is not part of the loaded FBX model; its skin weights will not reach the FBX export",
                mesh_index
            );
            continue;
        };
        imported_fbx.fbx_model.fbx_data[fbx_data_index].clusters =
            clusters_from_skin_data(skin, skeleton);
    }
}

#[cfg(test)]
mod tests;
