use glam::{Mat4, UVec4, Vec3, Vec4};
use thyllore_model_core::{BoneRemap, SkinData, INFLUENCES_PER_VERTEX};

use crate::asset::AssetStorage;
use crate::ecs::component::{Constrained, ConstraintSet, SpringBoneSetup, WithSpringBone};
use crate::ecs::resource::{
    AvatarSetupState, BoneGizmoData, ClipLibrary, CurveEditorState, CurveEditorTarget, EditHistory,
    FbxModelCache, HumanoidRigState, SkeletonSnapshot, SkinSnapshot, SpringBoneState,
    TimelineState,
};
use crate::ecs::storage::Component;
use crate::ecs::systems::avatar_setup_systems::{
    refresh_avatar_validation, skeleton_to_bone_inputs,
};
use crate::ecs::systems::humanoid_rig_systems::rebuild_humanoid_rig;
use crate::ecs::systems::spring_bone_edit_systems::reset_spring_bone_state;
use crate::ecs::systems::{
    find_bone_entity, pending_edit_change_parent_frame, renumber_bone_state, restore_bone_state,
    take_bone_state,
};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{track_change_parent_frame, ParentFrameChange, SourceClipId};
use thyllore_anim_core::{BoneId, ConstraintType, Skeleton, SkeletonId};
use thyllore_exporter_core::fbx::clusters_from_skin_data;
use thyllore_vulkan_core::resource::{GraphicsResources, MeshBuffer};

/// The skeleton the avatar setup and the model-wide edits work on.
pub(crate) fn avatar_skeleton_id(assets: &AssetStorage) -> Option<SkeletonId> {
    assets
        .skeletons
        .values()
        .next()
        .map(|asset| asset.skeleton_id)
}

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

/// A skeleton edit in progress: the state before it and where its steps have moved every bone so far.
pub(crate) struct SkeletonEdit {
    skeleton_id: SkeletonId,
    before: SkeletonSnapshot,
    remap: BoneRemap,
}

pub(crate) fn begin_skeleton_edit(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    skeleton_id: SkeletonId,
) -> anyhow::Result<SkeletonEdit> {
    let before = capture_skeleton_snapshot(world, assets, graphics, skeleton_id)
        .ok_or_else(|| anyhow::anyhow!("skeleton {skeleton_id} is not loaded"))?;
    let remap = BoneRemap::identity(before.skeleton.bone_count());

    Ok(SkeletonEdit {
        skeleton_id,
        before,
        remap,
    })
}

pub(crate) fn record_skeleton_edit(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
    edit: SkeletonEdit,
    description: &'static str,
) {
    let Some(after) = capture_skeleton_snapshot(world, assets, graphics, edit.skeleton_id) else {
        return;
    };
    if let Some(mut history) = world.get_resource_mut::<EditHistory>() {
        history.push_skeleton_edit(edit.before, after, edit.remap, description);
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

    restore_skeleton_snapshot(world, assets, graphics, edit.before, &bones_before_edit);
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

    refresh_after_skeleton_edit(world, assets, graphics);
    record_skeleton_edit(world, assets, graphics, edit, "Add bone");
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
    let skeleton = skeleton_mut(assets, skeleton_id)?;
    skeleton.set_bone_local_offset(bone_id, local_offset)?;

    refresh_after_skeleton_edit(world, assets, graphics);
    Ok(())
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

    refresh_after_skeleton_edit(world, assets, graphics);
    record_skeleton_edit(world, assets, graphics, edit, "Remove bone");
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

    refresh_after_skeleton_edit(world, assets, graphics);
    record_skeleton_edit(world, assets, graphics, edit, "Reparent bone");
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
        let key_change = keyed_parent_frame_change(world, bone, bone_id, &parent_frame_change)?;
        let reparented = skeleton.reparent_bone(bone_id, parent_id)?;

        if let Some(key_change) = key_change {
            rekey_bone_under_new_parent(world, bone_id, &key_change);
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
fn is_keyed_in_standard_space(world: &World, bone_before_edit: BoneId) -> bool {
    let Some(state) = world.get_resource::<HumanoidRigState>() else {
        return false;
    };

    state.rig.as_ref().is_some_and(|rig| {
        rig.mapping
            .by_role
            .values()
            .any(|&bone_index| bone_index as BoneId == bone_before_edit)
    })
}

fn clips_keying_bone(clips: &ClipLibrary, bone_id: BoneId) -> Vec<SourceClipId> {
    clips
        .all_clip_ids()
        .copied()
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
    bone_before_edit: BoneId,
    bone_id: BoneId,
    parent_frame_change: &Mat4,
) -> anyhow::Result<Option<ParentFrameChange>> {
    let is_keyed = !clips_keying_bone(&world.resource::<ClipLibrary>(), bone_id).is_empty();
    if !is_keyed || is_keyed_in_standard_space(world, bone_before_edit) {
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

/// Keeps the keyed motion of a moved bone: its keys in every clip follow the change of parent frame.
fn rekey_bone_under_new_parent(world: &mut World, bone_id: BoneId, change: &ParentFrameChange) {
    let mut clips = world.resource_mut::<ClipLibrary>();

    for id in clips_keying_bone(&clips, bone_id) {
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
    let clip_tracks = world
        .resource::<ClipLibrary>()
        .source_clips
        .iter()
        .map(|(id, source)| (*id, source.editable_clip.tracks.clone()))
        .collect();
    let humanoid_mapping = world
        .get_resource::<AvatarSetupState>()
        .map(|state| state.mapping.clone())
        .unwrap_or_default();

    Some(SkeletonSnapshot {
        skeleton_id,
        skeleton: skeleton.clone(),
        skins,
        humanoid_mapping,
        spring_setups: world
            .iter_components::<SpringBoneSetup>()
            .map(|(entity, setup)| (entity, setup.clone()))
            .collect(),
        constraint_sets: world
            .iter_components::<ConstraintSet>()
            .map(|(entity, set)| (entity, set.clone()))
            .collect(),
        clip_tracks,
    })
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
    restore_owned_components::<SpringBoneSetup, WithSpringBone>(world, snapshot.spring_setups);
    restore_owned_components::<ConstraintSet, Constrained>(world, snapshot.constraint_sets);
    {
        let mut clips = world.resource_mut::<ClipLibrary>();
        for (id, tracks) in snapshot.clip_tracks {
            if let Some(clip) = clips.rebind_mut(id) {
                clip.tracks = tracks;
            }
        }
    }
    if let Some(mut state) = world.get_resource_mut::<AvatarSetupState>() {
        state.mapping = snapshot.humanoid_mapping;
    }
    remap_displayed_bone_state(world, skeleton_id, bones_in_snapshot);

    let bone_state =
        take_bone_state(world).renumbered_in(skeleton_id, |bone| bones_in_snapshot.map(bone));
    refresh_after_skeleton_edit(world, assets, graphics);
    restore_bone_state(world, bone_state);
}

/// Makes the set of entities carrying `T` (and its marker `M`) equal to the snapshot's: entities the
/// snapshot does not name lose the component, since an edit may have created it.
fn restore_owned_components<T: Component, M: Component + Default>(
    world: &mut World,
    entries: Vec<(Entity, T)>,
) {
    let stale: Vec<Entity> = world
        .iter_components::<T>()
        .map(|(entity, _)| entity)
        .filter(|entity| !entries.iter().any(|(kept, _)| kept == entity))
        .collect();
    for entity in stale {
        world.remove_component::<T>(entity);
        world.remove_component::<M>(entity);
    }

    for (entity, component) in entries {
        world.insert_component(entity, component);
        world.insert_component(entity, M::default());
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
    for (_, setup) in world.iter_components_mut::<SpringBoneSetup>() {
        remap_spring_setup(setup, remap);
    }
    for (_, constraints) in world.iter_components_mut::<ConstraintSet>() {
        constraints
            .constraints
            .retain_mut(|entry| remap_constraint(&mut entry.constraint, remap));
    }

    let mut clips = world.resource_mut::<ClipLibrary>();
    let clip_ids: Vec<SourceClipId> = clips.all_clip_ids().copied().collect();
    for id in clip_ids {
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
    remap_humanoid_mapping(world, remap);
}

/// Follows the humanoid roles to their renumbered bones; a role whose bone was removed is dropped and reported.
fn remap_humanoid_mapping(world: &mut World, remap: &BoneRemap) {
    let Some(mut state) = world.get_resource_mut::<AvatarSetupState>() else {
        return;
    };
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

/// Follows the bones of one skeleton through `remap` in the timeline, spring and curve state, which name
/// bones of the displayed skeleton only.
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
        timeline.baked_bone_ids = timeline
            .baked_bone_ids
            .iter()
            .filter_map(|&b| remap.map(b))
            .collect();
    }
    if let Some(mut spring) = world.get_resource_mut::<SpringBoneState>() {
        spring.baked_bone_ids = spring
            .baked_bone_ids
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

/// Rebuilds everything derived from the skeleton: spring state, bone gizmo, setup bone list, FBX clusters.
pub fn refresh_after_skeleton_edit(
    world: &mut World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) {
    reset_spring_bone_state(world);

    let Some(skeleton_asset) = assets.skeletons.values().next() else {
        return;
    };
    let skeleton = &skeleton_asset.skeleton;
    if let Some(mut bone_gizmo) = world.get_resource_mut::<BoneGizmoData>() {
        bone_gizmo.cached_skeleton_id = Some(skeleton_asset.skeleton_id);
    }
    crate::ecs::systems::rebuild_bone_entities(world, assets);
    let mut state = world.resource_mut::<AvatarSetupState>();
    state.bones = skeleton_to_bone_inputs(skeleton);
    refresh_avatar_validation(&mut state);
    report_humanoid_rig_issues(&state);
    drop(state);

    sync_fbx_clusters(world, assets, graphics, skeleton_asset.skeleton_id);
    rebuild_humanoid_rig(world, assets);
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
    let mut fbx_cache = world.resource_mut::<FbxModelCache>();

    for (mesh_index, mesh) in graphics.meshes.iter().enumerate() {
        let Some(skin) = mesh.skin_data().filter(|s| s.skeleton_id == skeleton_id) else {
            continue;
        };
        let Some(fbx_data_index) = fbx_cache.fbx_data_index(mesh_index) else {
            msg_error!(
                "graphics mesh {} is not part of the loaded FBX model; its skin weights will not reach the FBX export",
                mesh_index
            );
            continue;
        };
        let clusters = clusters_from_skin_data(skin, skeleton);
        if let Some(fbx_model) = fbx_cache.fbx_model_mut() {
            fbx_model.fbx_data[fbx_data_index].clusters = clusters;
        }
    }
}

#[cfg(test)]
mod tests;
