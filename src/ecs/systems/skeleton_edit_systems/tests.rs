use super::*;
use crate::ecs::resource::EditHistory;
use crate::ecs::systems::humanoid_rig_systems::{find_active_skeleton_id, sync_humanoid_rig};
use glam::{Mat4, UVec4};

fn build_skin(influences: &[[(u32, f32); 4]]) -> SkinData {
    SkinData {
        skeleton_id: 0,
        bone_indices: influences
            .iter()
            .map(|v| UVec4::new(v[0].0, v[1].0, v[2].0, v[3].0))
            .collect(),
        bone_weights: influences
            .iter()
            .map(|v| Vec4::new(v[0].1, v[1].1, v[2].1, v[3].1))
            .collect(),
        base_positions: vec![Vec3::new(0.0, 0.0, 0.0); influences.len()],
        base_normals: vec![Vec3::new(0.0, 1.0, 0.0); influences.len()],
    }
}

fn remove_middle_of_three() -> (Vec<BoneId>, BoneRemap, Option<BoneId>) {
    let mut skeleton = Skeleton::new("s");
    let root = skeleton.add_bone("root", None);
    let middle = skeleton.add_bone("middle", Some(root));
    skeleton.add_bone("tip", Some(middle));
    skeleton.add_bone("side", Some(root));
    for bone in &mut skeleton.bones {
        bone.inverse_bind_pose = Mat4::IDENTITY;
    }
    let removed = skeleton.remove_bone(middle).unwrap();
    (removed.removed, removed.remap, removed.parent)
}

#[test]
fn removed_subtree_weight_moves_to_its_parent_and_merges() {
    let (removed, remap, parent) = remove_middle_of_three();
    let mut skin = build_skin(&[
        [(0, 0.5), (1, 0.3), (2, 0.2), (0, 0.0)],
        [(2, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
        [(3, 0.5), (1, 0.5), (0, 0.0), (0, 0.0)],
    ]);

    merge_removed_bone_weights(&mut skin, &removed, parent, &remap);

    assert_eq!(skin.bone_indices[0], UVec4::new(0, 0, 0, 0));
    assert!((skin.bone_weights[0].x - 1.0).abs() < 1e-6);
    assert_eq!(skin.bone_indices[1], UVec4::new(0, 0, 0, 0));
    assert!((skin.bone_weights[1].x - 1.0).abs() < 1e-6);
    assert_eq!(skin.bone_indices[2], UVec4::new(0, 1, 0, 0));
    assert!((skin.bone_weights[2].x - 0.5).abs() < 1e-6);
    assert!((skin.bone_weights[2].y - 0.5).abs() < 1e-6);
}

#[test]
fn reparent_that_renumbers_bones_moves_the_skin_influences_with_them() {
    let mut skeleton = Skeleton::new("s");
    let root = skeleton.add_bone("root", None);
    let middle = skeleton.add_bone("middle", Some(root));
    skeleton.add_bone("tip", Some(middle));
    let side = skeleton.add_bone("side", Some(root));
    let remap = skeleton.reparent_bone(middle, Some(side)).unwrap().remap;
    let mut skin = build_skin(&[[(1, 0.5), (2, 0.3), (3, 0.2), (0, 0.0)]]);

    renumber_skin_bones(&mut skin, &remap);

    assert_eq!(skin.bone_indices[0], UVec4::new(2, 3, 1, 0));
    assert_eq!(skin.bone_weights[0], Vec4::new(0.5, 0.3, 0.2, 0.0));
}

#[test]
fn removed_root_weight_is_dropped_and_the_rest_renormalized() {
    let mut skeleton = Skeleton::new("s");
    let root = skeleton.add_bone("root", None);
    skeleton.add_bone("child", Some(root));
    skeleton.add_bone("other", None);
    for bone in &mut skeleton.bones {
        bone.inverse_bind_pose = Mat4::IDENTITY;
    }
    let removed = skeleton.remove_bone(root).unwrap();
    let mut skin = build_skin(&[[(0, 0.25), (1, 0.25), (2, 0.5), (0, 0.0)]]);

    merge_removed_bone_weights(&mut skin, &removed.removed, removed.parent, &removed.remap);

    assert_eq!(skin.bone_indices[0], UVec4::new(0, 0, 0, 0));
    assert!((skin.bone_weights[0].x - 1.0).abs() < 1e-6);
}

#[test]
fn restoring_a_snapshot_without_a_setup_removes_the_setup_of_the_owner_only() {
    let mut world = World::new();
    let owner = world.spawn();
    let other_model = world.spawn();
    for model in [owner, other_model] {
        world.insert_component(model, SpringBoneSetup::default());
        world.insert_component(model, WithSpringBone);
    }

    restore_owned_component::<SpringBoneSetup, WithSpringBone>(&mut world, owner, None);

    assert!(!world.has_component::<SpringBoneSetup>(owner));
    assert!(!world.has_component::<WithSpringBone>(owner));
    assert!(world.has_component::<SpringBoneSetup>(other_model));
    assert!(world.has_component::<WithSpringBone>(other_model));
}

#[test]
fn restoring_a_snapshot_with_a_setup_gives_it_back_to_the_owner() {
    let mut world = World::new();
    let owner = world.spawn();
    let mut setup = SpringBoneSetup::default();
    setup.next_chain_id = 7;

    restore_owned_component::<SpringBoneSetup, WithSpringBone>(&mut world, owner, Some(setup));

    assert_eq!(
        world
            .get_component::<SpringBoneSetup>(owner)
            .map(|s| s.next_chain_id),
        Some(7)
    );
    assert!(world.has_component::<WithSpringBone>(owner));
}

#[test]
fn restore_skin_weights_writes_the_snapshot_back_when_sizes_match() {
    let mut skin = build_skin(&[[(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)]]);
    let snapshot = SkinSnapshot {
        mesh_index: 0,
        bone_indices: vec![UVec4::new(2, 1, 0, 0)],
        bone_weights: vec![Vec4::new(0.5, 0.5, 0.0, 0.0)],
    };

    restore_skin_weights(&mut skin, &snapshot);

    assert_eq!(skin.bone_indices[0], UVec4::new(2, 1, 0, 0));
    assert_eq!(skin.bone_weights[0], Vec4::new(0.5, 0.5, 0.0, 0.0));
}

#[test]
fn constraints_that_lose_a_bone_are_dropped_and_others_renumbered() {
    let (_, remap, _) = remove_middle_of_three();
    let mut kept = ConstraintType::Position(thyllore_anim_core::PositionConstraintData {
        constrained_bone: 3,
        target_bone: 0,
        ..Default::default()
    });
    let mut dropped = ConstraintType::Aim(thyllore_anim_core::AimConstraintData {
        source_bone: 1,
        target_bone: 2,
        ..Default::default()
    });

    assert!(remap_constraint(&mut kept, &remap));
    assert!(!remap_constraint(&mut dropped, &remap));
    match kept {
        ConstraintType::Position(data) => assert_eq!(data.constrained_bone, 1),
        _ => unreachable!(),
    }
}

#[test]
fn spring_chains_drop_removed_joints_and_empty_chains() {
    let (_, remap, _) = remove_middle_of_three();
    let mut setup = SpringBoneSetup::default();
    setup.chains.push(crate::ecs::component::SpringChain {
        joints: vec![
            crate::ecs::component::SpringJointParam {
                bone_id: 1,
                ..Default::default()
            },
            crate::ecs::component::SpringJointParam {
                bone_id: 3,
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    setup.chains.push(crate::ecs::component::SpringChain {
        joints: vec![crate::ecs::component::SpringJointParam {
            bone_id: 1,
            ..Default::default()
        }],
        ..Default::default()
    });

    remap_spring_setup(&mut setup, &remap);

    assert_eq!(setup.chains.len(), 1);
    assert_eq!(setup.chains[0].joints.len(), 1);
    assert_eq!(setup.chains[0].joints[0].bone_id, 1);
}

#[test]
fn humanoid_mapping_follows_renumbered_bones_and_drops_removed_roles() {
    use thyllore_avatar_core::humanoid::HumanoidRole;

    let (_, remap, _) = remove_middle_of_three();
    let mut state = AvatarSetupState::default();
    state.mapping.by_role.insert(HumanoidRole::Hips, 0);
    state.mapping.by_role.insert(HumanoidRole::Spine, 1);
    state.mapping.by_role.insert(HumanoidRole::Head, 3);

    remap_humanoid_mapping(&mut state, &remap);

    let mapping = &state.mapping;
    assert_eq!(mapping.by_role.get(&HumanoidRole::Hips), Some(&0));
    assert_eq!(mapping.by_role.get(&HumanoidRole::Spine), None);
    assert_eq!(mapping.by_role.get(&HumanoidRole::Head), Some(&1));
}

#[test]
fn spring_chain_tail_follows_renumbered_bones_and_clears_when_removed() {
    let (_, remap, _) = remove_middle_of_three();
    let mut setup = SpringBoneSetup::default();
    let joint = |bone_id| crate::ecs::component::SpringJointParam {
        bone_id,
        ..Default::default()
    };
    setup.chains.push(crate::ecs::component::SpringChain {
        joints: vec![joint(0)],
        tail_bone_id: Some(3),
        ..Default::default()
    });
    setup.chains.push(crate::ecs::component::SpringChain {
        joints: vec![joint(0)],
        tail_bone_id: Some(1),
        ..Default::default()
    });

    remap_spring_setup(&mut setup, &remap);

    assert_eq!(setup.chains[0].tail_bone_id, Some(1));
    assert_eq!(setup.chains[1].tail_bone_id, None);
}

#[test]
fn renumbered_clip_tracks_mark_their_source_dirty_for_the_playback_asset() {
    use thyllore_anim_core::editable::{EditableAnimationClip, SourceClip};

    let (_, remap, _) = remove_middle_of_three();
    let mut world = World::new();
    let mut clips = ClipLibrary::new();
    let mut clip = EditableAnimationClip::new(7);
    clip.add_track(3, "side".to_string());
    clips.insert_source(7, SourceClip::new(7, "walk".to_string(), clip));
    clips.mark_clean(7);
    world.insert_resource(clips);

    remap_bone_references(&mut world, 0, &remap);

    let clips = world.resource::<ClipLibrary>();
    assert!(clips.is_dirty(7));
    assert_eq!(clips.get(7).unwrap().tracks[&1].bone_id, 1);
}

#[test]
fn renumbering_leaves_the_user_clip_another_model_plays() {
    use crate::ecs::component::ClipSchedule;
    use crate::ecs::systems::clip_schedule_add_instance;
    use thyllore_anim_core::editable::{EditableAnimationClip, SourceClip};

    let (_, remap, _) = remove_middle_of_three();
    let mut world = World::new();
    let mut clips = ClipLibrary::new();
    let mut clip = EditableAnimationClip::new(7);
    clip.add_track(3, "side".to_string());
    clips.insert_source(7, SourceClip::new(7, "walk".to_string(), clip));
    clips.mark_clean(7);
    world.insert_resource(clips);
    let other_model = world.spawn();
    let mut schedule = ClipSchedule::new();
    clip_schedule_add_instance(&mut schedule, 7, 1.0);
    world.insert_component(other_model, schedule);

    remap_bone_references(&mut world, 0, &remap);

    let clips = world.resource::<ClipLibrary>();
    assert!(!clips.is_dirty(7));
    assert_eq!(clips.get(7).unwrap().tracks[&3].bone_id, 3);
}

#[test]
fn skeleton_snapshot_carries_the_humanoid_mapping() {
    use crate::asset::SkeletonAsset;
    use thyllore_avatar_core::humanoid::HumanoidRole;

    use crate::ecs::component::{SkeletonBoneTable, SkeletonBones};

    let mut world = World::new();
    world.insert_resource(ClipLibrary::new());
    let mut state = AvatarSetupState::default();
    state.mapping.by_role.insert(HumanoidRole::Head, 2);
    let owner = world.spawn();
    let skeleton_root = world.spawn();
    world.insert_component(owner, state);
    world.insert_component(
        owner,
        SkeletonBones {
            tables: vec![SkeletonBoneTable {
                skeleton_id: 0,
                root: skeleton_root,
                entities: Vec::new(),
                spare_entities: Vec::new(),
            }],
        },
    );
    let mut assets = AssetStorage::new();
    assets.add_skeleton(SkeletonAsset {
        id: 0,
        skeleton_id: 0,
        skeleton: Skeleton::new("s"),
    });

    let snapshot =
        capture_skeleton_snapshot(&world, &assets, &GraphicsResources::default(), 0).unwrap();

    assert_eq!(
        snapshot.humanoid_mapping.by_role.get(&HumanoidRole::Head),
        Some(&2)
    );
}

fn humanoid_edit_world(fbx_path: &std::path::Path) -> (World, AssetStorage) {
    let (mut world, assets) =
        crate::ecs::systems::humanoid_rig_systems::test_humanoid_world(fbx_path);
    world.insert_resource(ClipLibrary::default());
    sync_humanoid_rig(&mut world, &assets);
    (world, assets)
}

fn rig_hips_height(world: &World) -> f32 {
    crate::ecs::systems::humanoid_rig_systems::test_model_rig(&world)
        .rig
        .as_ref()
        .expect("test_humanoid builds a rig")
        .context
        .hips_height
}

#[test]
fn scaling_the_model_rebuilds_the_rig_context_before_the_next_frame() {
    let Ok(temp_dir) = tempfile::tempdir() else {
        return;
    };
    let (fbx_path, _) =
        crate::ecs::systems::humanoid_rig_systems::copy_test_humanoid_fixture(temp_dir.path());
    let (mut world, mut assets) = humanoid_edit_world(&fbx_path);
    let mut graphics = GraphicsResources::default();
    let height_before = rig_hips_height(&world);

    let model = crate::ecs::systems::model_load_systems::find_active_model_entity(&world)
        .expect("the fixture holds a model");
    let edit = crate::ecs::systems::model_scale_edit(&world, model, 0.01);

    crate::ecs::systems::apply_model_scale(&mut world, &mut assets, &mut graphics, &edit).unwrap();

    let height_after = rig_hips_height(&world);
    assert!(
        (height_after - height_before * 0.01).abs() < 1e-6,
        "hips height {height_after} should follow the scaled skeleton ({height_before} * 0.01)"
    );
}

#[test]
fn adding_a_bone_registers_it_in_the_rig_track_table() {
    let Ok(temp_dir) = tempfile::tempdir() else {
        return;
    };
    let (fbx_path, _) =
        crate::ecs::systems::humanoid_rig_systems::copy_test_humanoid_fixture(temp_dir.path());
    let (mut world, mut assets) = humanoid_edit_world(&fbx_path);
    let graphics = GraphicsResources::default();
    let skeleton_id = find_active_skeleton_id(&world).unwrap();
    let hips = assets
        .get_skeleton_by_skeleton_id(skeleton_id)
        .unwrap()
        .bone_name_to_id["Hips"];

    let bone_id = add_skeleton_bone(
        &mut world,
        &mut assets,
        &graphics,
        skeleton_id,
        hips,
        "Extra",
        Vec3::new(0.0, 0.1, 0.0),
    )
    .unwrap();

    let table =
        crate::ecs::systems::humanoid_rig_systems::engine_bone_name_to_id(&world, &assets).unwrap();
    assert_eq!(table.get("Extra"), Some(&bone_id));
}

const EDITED_SKELETON: SkeletonId = 5;
const OTHER_SKELETON: SkeletonId = 9;

fn four_bone_skeleton(skeleton_id: SkeletonId) -> Skeleton {
    let mut skeleton = Skeleton::new("four");
    skeleton.id = skeleton_id;
    let root = skeleton.add_bone("root", None);
    let middle = skeleton.add_bone("middle", Some(root));
    skeleton.add_bone("tip", Some(middle));
    skeleton.add_bone("side", Some(root));

    let rest_translations = [Vec3::Y, Vec3::Y, Vec3::Y, Vec3::X];
    for (bone, translation) in skeleton.bones.iter_mut().zip(rest_translations) {
        bone.local_transform = Mat4::from_translation(translation);
    }
    skeleton
}

fn skeleton_edit_world(skeleton_ids: &[SkeletonId]) -> (World, AssetStorage) {
    use crate::asset::SkeletonAsset;
    use crate::ecs::component::{SkeletonBoneTable, SkeletonBones};
    use crate::ecs::resource::{AssetEditQueue, EntitySelection, UiToast};

    let mut world = World::new();
    world.insert_resource(ClipLibrary::new());
    world.insert_resource(EditHistory::default());
    world.insert_resource(EntitySelection::default());
    world.insert_resource(AssetEditQueue::default());
    world.insert_resource(UiToast::default());

    let mut assets = AssetStorage::new();
    let owner = world.spawn();
    let mut tables = Vec::new();
    for &skeleton_id in skeleton_ids {
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id,
            skeleton: four_bone_skeleton(skeleton_id),
        });
        tables.push(SkeletonBoneTable {
            skeleton_id,
            root: world.spawn(),
            entities: Vec::new(),
            spare_entities: Vec::new(),
        });
    }
    world.insert_component(owner, SkeletonBones { tables });
    crate::ecs::systems::rebuild_bone_entities(&mut world, &assets);

    (world, assets)
}

fn bone_names(assets: &AssetStorage, skeleton_id: SkeletonId) -> Vec<String> {
    assets
        .get_skeleton_by_skeleton_id(skeleton_id)
        .unwrap()
        .bones
        .iter()
        .map(|bone| bone.name.clone())
        .collect()
}

fn selected_bone_name(world: &World, assets: &AssetStorage, skeleton_id: SkeletonId) -> String {
    use crate::ecs::component::BoneEntity;
    use crate::ecs::resource::EntitySelection;

    let selected = world.resource::<EntitySelection>().selected_entity.unwrap();
    let bone = world.get_component::<BoneEntity>(selected).unwrap().clone();
    assert_eq!(bone.skeleton_id, skeleton_id);

    bone_names(assets, skeleton_id)[bone.bone_id as usize].clone()
}

fn select_bone_named(
    world: &mut World,
    assets: &AssetStorage,
    skeleton_id: SkeletonId,
    name: &str,
) {
    use crate::ecs::resource::EntitySelection;
    use crate::ecs::systems::{find_bone_entity, hierarchy_select};

    let bone_id = assets
        .get_skeleton_by_skeleton_id(skeleton_id)
        .unwrap()
        .bone_name_to_id[name];
    let entity = find_bone_entity(world, skeleton_id, bone_id).unwrap();
    hierarchy_select(&mut world.resource_mut::<EntitySelection>(), entity);
}

fn undo_skeleton_edit(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &mut GraphicsResources,
) {
    use crate::ecs::resource::HistoryCommand;
    use crate::ecs::systems::apply_history_command;

    apply_history_command(
        &mut SceneEdit::new(world, assets, graphics),
        HistoryCommand::Undo,
    );
}

#[test]
fn undoing_a_reparent_that_renumbered_bones_keeps_the_same_bone_selected() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    reparent_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[1],
        Some(3),
    )
    .unwrap();
    assert_eq!(
        bone_names(&assets, EDITED_SKELETON),
        ["root", "side", "middle", "tip"]
    );
    select_bone_named(&mut world, &assets, EDITED_SKELETON, "middle");

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(
        bone_names(&assets, EDITED_SKELETON),
        ["root", "middle", "tip", "side"]
    );
    assert_eq!(
        selected_bone_name(&world, &assets, EDITED_SKELETON),
        "middle"
    );
}

fn bone_offset(assets: &AssetStorage, skeleton_id: SkeletonId, bone_id: BoneId) -> Vec3 {
    let skeleton = assets.get_skeleton_by_skeleton_id(skeleton_id).unwrap();

    skeleton
        .get_bone(bone_id)
        .unwrap()
        .local_transform
        .w_axis
        .truncate()
}

fn drag_bone_offset_in_scopes(
    world: &mut World,
    assets: &mut AssetStorage,
    graphics: &GraphicsResources,
    offsets: &[Vec3],
) {
    use crate::ecs::systems::{close_edit_scope, open_edit_scope};

    for &offset in offsets {
        open_edit_scope(world);
        set_skeleton_bone_offset(world, assets, graphics, EDITED_SKELETON, 3, offset).unwrap();
        close_edit_scope(world, "Edit asset");
    }
}

#[test]
fn undoing_a_bone_offset_returns_the_offset_and_keeps_the_bone_entities() {
    use crate::ecs::systems::find_bone_entity;

    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    drag_bone_offset_in_scopes(&mut world, &mut assets, &graphics, &[Vec3::Z]);
    let offset_after_edit = bone_offset(&assets, EDITED_SKELETON, 3);

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(offset_after_edit, Vec3::Z);
    assert_eq!(bone_offset(&assets, EDITED_SKELETON, 3), Vec3::X);
    assert!(find_bone_entity(&world, EDITED_SKELETON, 3).is_some());
    assert!(!world.resource::<EditHistory>().can_undo());
}

#[test]
fn a_bone_offset_and_its_undo_leave_the_user_clip_bound_to_another_model() {
    use crate::ecs::component::ImportedModel;
    use thyllore_anim_core::editable::{EditableAnimationClip, SourceClip};

    const CLIP_OF_ANOTHER_MODEL: u64 = 7;
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let edited_model = find_skeleton_owner(&world, EDITED_SKELETON).unwrap();
    world.insert_component(
        edited_model,
        ImportedModel {
            skeleton_ids: vec![EDITED_SKELETON],
            ..ImportedModel::default()
        },
    );
    let mut clip = EditableAnimationClip::new(CLIP_OF_ANOTHER_MODEL);
    clip.add_track(0, "bone of another model".to_string());
    world.resource_mut::<ClipLibrary>().insert_source(
        CLIP_OF_ANOTHER_MODEL,
        SourceClip::new(CLIP_OF_ANOTHER_MODEL, "walk".to_string(), clip.clone()),
    );

    drag_bone_offset_in_scopes(&mut world, &mut assets, &graphics, &[Vec3::Z]);
    let clip_after_edit = world
        .resource::<ClipLibrary>()
        .get(CLIP_OF_ANOTHER_MODEL)
        .cloned();
    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(clip_after_edit.as_ref(), Some(&clip));
    assert_eq!(
        world.resource::<ClipLibrary>().get(CLIP_OF_ANOTHER_MODEL),
        Some(&clip)
    );
}

#[test]
fn the_offsets_of_one_drag_are_one_entry_holding_the_offset_before_the_drag() {
    use crate::ecs::resource::EditGesture;

    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    world.insert_resource(EditGesture {
        is_continuing: true,
        ..EditGesture::default()
    });
    let dragged_offsets = [Vec3::new(1.0, 0.5, 0.0), Vec3::Z];
    drag_bone_offset_in_scopes(&mut world, &mut assets, &graphics, &dragged_offsets);
    let entries_of_the_drag = world.resource::<EditHistory>().undo_descriptions().len();

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(entries_of_the_drag, 1);
    assert_eq!(bone_offset(&assets, EDITED_SKELETON, 3), Vec3::X);
}

#[test]
fn undo_and_redo_of_a_bone_offset_trade_the_rest_transforms_of_its_subtree_exactly() {
    use crate::ecs::resource::HistoryCommand;
    use crate::ecs::systems::apply_history_command;

    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let skeleton_before = assets
        .get_skeleton_by_skeleton_id(EDITED_SKELETON)
        .unwrap()
        .clone();
    drag_bone_offset_in_scopes(
        &mut world,
        &mut assets,
        &graphics,
        &[Vec3::new(0.3, 0.7, 0.1)],
    );
    let skeleton_after = assets
        .get_skeleton_by_skeleton_id(EDITED_SKELETON)
        .unwrap()
        .clone();

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);
    let skeleton_after_undo = assets
        .get_skeleton_by_skeleton_id(EDITED_SKELETON)
        .unwrap()
        .clone();
    apply_history_command(
        &mut SceneEdit::new(&mut world, &mut assets, &mut graphics),
        HistoryCommand::Redo,
    );

    assert_ne!(skeleton_after, skeleton_before);
    assert_eq!(skeleton_after_undo, skeleton_before);
    assert_eq!(
        assets.get_skeleton_by_skeleton_id(EDITED_SKELETON).unwrap(),
        &skeleton_after
    );
}

fn select_bone_in_scope(
    world: &mut World,
    assets: &AssetStorage,
    skeleton_id: SkeletonId,
    name: &str,
) {
    use crate::ecs::systems::run_edit_scope;

    run_edit_scope(world, "Select", |world| {
        select_bone_named(world, assets, skeleton_id, name)
    });
}

#[test]
fn a_selection_made_before_a_skeleton_edit_names_the_same_bones_once_the_edit_is_undone() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    select_bone_in_scope(&mut world, &assets, EDITED_SKELETON, "middle");
    select_bone_in_scope(&mut world, &assets, EDITED_SKELETON, "tip");
    add_skeleton_bone(
        &mut world,
        &mut assets,
        &graphics,
        EDITED_SKELETON,
        3,
        "extra",
        Vec3::Z,
    )
    .unwrap();

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);
    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(
        selected_bone_name(&world, &assets, EDITED_SKELETON),
        "middle"
    );
}

#[test]
fn undoing_a_bone_pose_that_was_never_keyed_takes_the_pose_back_and_rests_the_bone() {
    use crate::ecs::component::PendingTransformEdit;
    use crate::ecs::systems::{
        find_bone_entity, rest_bone_transform, run_edit_scope, write_edited_transform,
        write_pending_edits_of_unposed_bones,
    };
    use crate::ecs::world::Transform;

    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let bone = find_bone_entity(&world, EDITED_SKELETON, 1).unwrap();
    let rest = rest_bone_transform(&world, &assets, bone).unwrap();
    let posed = Transform {
        translation: rest.translation + Vec3::X,
        ..rest.clone()
    };

    run_edit_scope(&mut world, "Move bone", |world| {
        write_edited_transform(world, bone, posed.clone())
    });
    write_pending_edits_of_unposed_bones(&mut world, &assets, &[]);
    let transform_while_posed = world.get_component::<Transform>(bone).cloned();
    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);
    write_pending_edits_of_unposed_bones(&mut world, &assets, &[]);

    assert_eq!(transform_while_posed, Some(posed));
    assert!(!world.has_component::<PendingTransformEdit>(bone));
    assert_eq!(world.get_component::<Transform>(bone).cloned(), Some(rest));
}

#[test]
fn a_bone_added_again_by_redo_takes_the_entity_it_had() {
    use crate::ecs::resource::HistoryCommand;
    use crate::ecs::systems::{apply_history_command, find_bone_entity};

    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let added_bone = add_skeleton_bone(
        &mut world,
        &mut assets,
        &graphics,
        EDITED_SKELETON,
        3,
        "extra",
        Vec3::Z,
    )
    .unwrap();
    let entity_after_add = find_bone_entity(&world, EDITED_SKELETON, added_bone);

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);
    let entity_after_undo = find_bone_entity(&world, EDITED_SKELETON, added_bone);
    apply_history_command(
        &mut SceneEdit::new(&mut world, &mut assets, &mut graphics),
        HistoryCommand::Redo,
    );

    assert!(entity_after_add.is_some());
    assert_eq!(entity_after_undo, None);
    assert_eq!(
        find_bone_entity(&world, EDITED_SKELETON, added_bone),
        entity_after_add
    );
}

#[test]
fn undoing_an_added_bone_drops_its_selection() {
    use crate::ecs::resource::EntitySelection;

    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    add_skeleton_bone(
        &mut world,
        &mut assets,
        &graphics,
        EDITED_SKELETON,
        3,
        "extra",
        Vec3::Z,
    )
    .unwrap();
    select_bone_named(&mut world, &assets, EDITED_SKELETON, "extra");

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(world.resource::<EntitySelection>().selected_entity, None);
}

#[test]
fn a_skeleton_edit_changes_the_named_skeleton_and_leaves_the_other_one() {
    let (mut world, mut assets) = skeleton_edit_world(&[OTHER_SKELETON, EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    select_bone_named(&mut world, &assets, OTHER_SKELETON, "side");

    remove_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[1],
    )
    .unwrap();

    assert_eq!(bone_names(&assets, EDITED_SKELETON), ["root", "side"]);
    assert_eq!(
        bone_names(&assets, OTHER_SKELETON),
        ["root", "middle", "tip", "side"]
    );
    assert_eq!(selected_bone_name(&world, &assets, OTHER_SKELETON), "side");
}

#[test]
fn removing_several_bones_is_one_edit_over_the_ids_before_it() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();

    remove_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[1, 2, 3],
    )
    .unwrap();

    assert_eq!(bone_names(&assets, EDITED_SKELETON), ["root"]);
    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);
    assert_eq!(
        bone_names(&assets, EDITED_SKELETON),
        ["root", "middle", "tip", "side"]
    );
}

#[test]
fn a_reparented_bone_keeps_its_keyed_motion_in_skeleton_space() {
    use crate::ecs::systems::sample_clip_to_pose;
    use thyllore_anim_core::editable::{
        clip_add_keyframe, clip_to_animation, EditableAnimationClip, PropertyType, SourceClip,
    };
    use thyllore_anim_core::{compute_pose_global_transforms, create_pose_from_rest};

    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let mut clip = EditableAnimationClip::new(7);
    clip.duration = 1.0;
    clip.add_track(2, "tip".to_string());
    for (property, value) in [
        (PropertyType::TranslationX, 0.5),
        (PropertyType::TranslationY, 2.0),
        (PropertyType::TranslationZ, 0.0),
        (PropertyType::RotationZ, 40.0),
    ] {
        clip_add_keyframe(&mut clip, 2, property, 0.0, value);
    }
    world
        .resource_mut::<ClipLibrary>()
        .insert_source(7, SourceClip::new(7, "wave".to_string(), clip));

    let tip_in_skeleton_space = |world: &World, assets: &AssetStorage| {
        let skeleton = assets.get_skeleton_by_skeleton_id(EDITED_SKELETON).unwrap();
        let clips = world.resource::<ClipLibrary>();
        let animation = clip_to_animation("clip", clips.get(7).unwrap());
        let mut pose = create_pose_from_rest(skeleton);
        sample_clip_to_pose(&animation, 0.0, skeleton, &mut pose, false);

        compute_pose_global_transforms(skeleton, &pose)[skeleton.bone_name_to_id["tip"] as usize]
    };
    let before = tip_in_skeleton_space(&world, &assets);

    reparent_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[2],
        Some(3),
    )
    .unwrap();

    let after = tip_in_skeleton_space(&world, &assets);
    assert!(after.abs_diff_eq(before, 1e-4), "{after} != {before}");
}

fn bone_entity_named(
    world: &World,
    assets: &AssetStorage,
    skeleton_id: SkeletonId,
    name: &str,
) -> Entity {
    let bone_id = assets
        .get_skeleton_by_skeleton_id(skeleton_id)
        .unwrap()
        .bone_name_to_id[name];

    crate::ecs::systems::find_bone_entity(world, skeleton_id, bone_id).unwrap()
}

fn edit_bone_translation(
    world: &mut World,
    assets: &AssetStorage,
    skeleton_id: SkeletonId,
    name: &str,
    translation: Vec3,
) {
    use crate::ecs::component::PendingTransformEdit;
    use crate::ecs::world::Transform;

    let entity = bone_entity_named(world, assets, skeleton_id, name);
    let edited = Transform {
        translation,
        ..Transform::default()
    };
    world.insert_component(entity, PendingTransformEdit(edited));
}

fn edited_bone_translation(
    world: &World,
    assets: &AssetStorage,
    skeleton_id: SkeletonId,
    name: &str,
) -> Option<Vec3> {
    use crate::ecs::component::PendingTransformEdit;

    let entity = bone_entity_named(world, assets, skeleton_id, name);
    world
        .get_component::<PendingTransformEdit>(entity)
        .map(|pending| pending.0.translation)
}

#[test]
fn an_unkeyed_edit_stays_on_its_bone_when_other_bones_are_removed() {
    let (mut world, mut assets) = skeleton_edit_world(&[OTHER_SKELETON, EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    edit_bone_translation(&mut world, &assets, EDITED_SKELETON, "side", Vec3::Z);
    edit_bone_translation(&mut world, &assets, EDITED_SKELETON, "tip", Vec3::X);
    edit_bone_translation(&mut world, &assets, OTHER_SKELETON, "tip", Vec3::NEG_Z);

    remove_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[1],
    )
    .unwrap();

    assert_eq!(bone_names(&assets, EDITED_SKELETON), ["root", "side"]);
    assert_eq!(
        edited_bone_translation(&world, &assets, EDITED_SKELETON, "side"),
        Some(Vec3::Z)
    );
    assert_eq!(
        edited_bone_translation(&world, &assets, EDITED_SKELETON, "root"),
        None
    );
    assert_eq!(
        edited_bone_translation(&world, &assets, OTHER_SKELETON, "tip"),
        Some(Vec3::NEG_Z)
    );
}

#[test]
fn undoing_a_removal_keeps_the_state_of_a_bone_numbered_past_the_remaining_ones() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    remove_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[1],
    )
    .unwrap();
    select_bone_named(&mut world, &assets, EDITED_SKELETON, "side");
    edit_bone_translation(&mut world, &assets, EDITED_SKELETON, "side", Vec3::Z);

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(
        bone_names(&assets, EDITED_SKELETON),
        ["root", "middle", "tip", "side"]
    );
    assert_eq!(selected_bone_name(&world, &assets, EDITED_SKELETON), "side");
    assert_eq!(
        edited_bone_translation(&world, &assets, EDITED_SKELETON, "side"),
        Some(Vec3::Z)
    );
}

#[test]
fn undoing_a_removal_gives_the_removed_bone_its_selection_and_unkeyed_edit_back() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    select_bone_named(&mut world, &assets, EDITED_SKELETON, "tip");
    edit_bone_translation(&mut world, &assets, EDITED_SKELETON, "tip", Vec3::X);
    remove_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[2],
    )
    .unwrap();
    let selected_after_removal = world
        .resource::<crate::ecs::resource::EntitySelection>()
        .selected_entity;

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    assert_eq!(selected_after_removal, None);
    assert_eq!(selected_bone_name(&world, &assets, EDITED_SKELETON), "tip");
    assert_eq!(
        edited_bone_translation(&world, &assets, EDITED_SKELETON, "tip"),
        Some(Vec3::X)
    );
}

#[test]
fn a_recorded_skeleton_edit_counts_the_skeleton_it_holds_as_history_memory() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let bones_before_removal = &assets
        .get_skeleton_by_skeleton_id(EDITED_SKELETON)
        .unwrap()
        .bones;
    let bone_bytes_before_removal = std::mem::size_of_val(bones_before_removal.as_slice()) as u64;

    remove_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[1],
    )
    .unwrap();

    assert!(bone_bytes_before_removal > 0);
    assert!(world.resource::<EditHistory>().held_bytes().cpu >= bone_bytes_before_removal);
}

#[test]
fn an_unkeyed_edit_of_a_reparented_bone_follows_the_change_of_parent_frame() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let edited_under_middle = Vec3::new(0.5, 2.0, 0.0);
    edit_bone_translation(
        &mut world,
        &assets,
        EDITED_SKELETON,
        "tip",
        edited_under_middle,
    );

    reparent_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[2],
        Some(3),
    )
    .unwrap();

    let middle_in_skeleton_space = Vec3::new(0.0, 2.0, 0.0);
    let side_in_skeleton_space = Vec3::new(1.0, 1.0, 0.0);
    let edited_under_side = edited_bone_translation(&world, &assets, EDITED_SKELETON, "tip")
        .expect("the edit outlives the reparent");
    assert!(edited_under_side.abs_diff_eq(
        middle_in_skeleton_space + edited_under_middle - side_in_skeleton_space,
        1e-5
    ));
}

#[test]
fn undoing_a_reparent_returns_the_unkeyed_edit_to_the_frame_of_the_parent_it_had() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let edited_under_middle = Vec3::new(0.5, 2.0, 0.0);
    edit_bone_translation(
        &mut world,
        &assets,
        EDITED_SKELETON,
        "tip",
        edited_under_middle,
    );
    reparent_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[2],
        Some(3),
    )
    .unwrap();

    undo_skeleton_edit(&mut world, &mut assets, &mut graphics);

    let edited_after_undo = edited_bone_translation(&world, &assets, EDITED_SKELETON, "tip")
        .expect("the edit outlives the undo");
    assert!(
        edited_after_undo.abs_diff_eq(edited_under_middle, 1e-5),
        "{edited_after_undo} != {edited_under_middle}"
    );
}

fn key_tip_translation(world: &mut World, translation: Vec3) {
    use thyllore_anim_core::editable::{
        clip_add_keyframe, EditableAnimationClip, PropertyType, SourceClip,
    };

    let mut clip = EditableAnimationClip::new(7);
    clip.duration = 1.0;
    clip.add_track(2, "tip".to_string());
    for (property, value) in [
        (PropertyType::TranslationX, translation.x),
        (PropertyType::TranslationY, translation.y),
        (PropertyType::TranslationZ, translation.z),
    ] {
        clip_add_keyframe(&mut clip, 2, property, 0.0, value);
    }
    world
        .resource_mut::<ClipLibrary>()
        .insert_source(7, SourceClip::new(7, "wave".to_string(), clip));
}

fn keyed_translation(world: &World, bone_id: BoneId) -> Vec3 {
    use thyllore_anim_core::editable::{curve_sample, PropertyType};

    let clips = world.resource::<ClipLibrary>();
    let track = &clips.get(7).unwrap().tracks[&bone_id];
    let sample = |property| curve_sample(track.get_curve(property), 0.0).unwrap();
    Vec3::new(
        sample(PropertyType::TranslationX),
        sample(PropertyType::TranslationY),
        sample(PropertyType::TranslationZ),
    )
}

fn name_tip_a_humanoid_role(world: &mut World) {
    use thyllore_avatar_core::humanoid::HumanoidRole;

    let Ok(temp_dir) = tempfile::tempdir() else {
        return;
    };
    let (fbx_path, _) =
        crate::ecs::systems::humanoid_rig_systems::copy_test_humanoid_fixture(temp_dir.path());
    let (humanoid_world, _) = humanoid_edit_world(&fbx_path);
    let mut rig_state =
        crate::ecs::systems::humanoid_rig_systems::test_model_rig(&humanoid_world).clone();
    let rig = rig_state.rig.as_mut().expect("test_humanoid builds a rig");
    rig.mapping.by_role = [(HumanoidRole::Head, 2)].into_iter().collect();

    let edited_model = crate::ecs::systems::find_skeleton_owner(world, EDITED_SKELETON)
        .expect("the edited skeleton has an owner");
    world.insert_component(edited_model, rig_state);
}

#[test]
fn a_role_bone_moved_after_a_renumbering_move_keeps_its_standard_space_keys() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    let keyed_in_standard_space = Vec3::new(0.5, 2.0, 0.0);
    key_tip_translation(&mut world, keyed_in_standard_space);
    name_tip_a_humanoid_role(&mut world);

    reparent_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[1, 2],
        Some(3),
    )
    .unwrap();

    assert_eq!(
        bone_names(&assets, EDITED_SKELETON),
        ["root", "side", "middle", "tip"]
    );
    assert_eq!(keyed_translation(&world, 3), keyed_in_standard_space);
}

#[test]
fn a_reparent_whose_keys_cannot_follow_leaves_the_skeleton_and_the_unkeyed_edit_untouched() {
    let (mut world, mut assets) = skeleton_edit_world(&[EDITED_SKELETON]);
    let mut graphics = GraphicsResources::default();
    assets.skeletons.values_mut().next().unwrap().skeleton.bones[3].local_transform =
        Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0));
    key_tip_translation(&mut world, Vec3::new(0.5, 2.0, 0.0));
    let edited_under_middle = Vec3::new(4.0, 2.0, 0.0);
    edit_bone_translation(
        &mut world,
        &assets,
        EDITED_SKELETON,
        "tip",
        edited_under_middle,
    );

    let reparented = reparent_skeleton_bones(
        &mut world,
        &mut assets,
        &mut graphics,
        EDITED_SKELETON,
        &[2],
        Some(3),
    );

    assert!(reparented.is_err());
    let skeleton = assets.get_skeleton_by_skeleton_id(EDITED_SKELETON).unwrap();
    assert_eq!(skeleton.bones[2].parent_id, Some(1));
    assert_eq!(
        edited_bone_translation(&world, &assets, EDITED_SKELETON, "tip"),
        Some(edited_under_middle)
    );
}
