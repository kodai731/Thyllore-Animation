use crate::asset::AssetStorage;
use crate::ecs::component::ClipSchedule;
use crate::ecs::resource::ClipLibrary;
use crate::ecs::systems::{blend_poses_override, sample_clip_to_pose};
use crate::ecs::world::{Animator, Entity, World};
use thyllore_anim_core::create_pose_from_rest;
use thyllore_anim_core::editable::BlendMode;
use thyllore_anim_core::{Skeleton, SkeletonId, SkeletonPose};

use super::collect::collect_active_instances;
use super::{ActiveInstanceInfo, AnimatedEntityInfo};
use crate::ecs::systems::pose_blend_systems::blend_poses_additive;

pub(crate) fn evaluate_entity_blend(
    info: &AnimatedEntityInfo,
    assets: &AssetStorage,
) -> Option<SkeletonPose> {
    let skeleton = assets.get_skeleton_by_skeleton_id(info.skeleton_id)?;

    Some(blend_layers(
        skeleton,
        &info.active_instances,
        info.looping,
        assets,
    ))
}

/// The clips' pose of `entity` at `time`, without spring bones, constraints and pending edits; `None` when no clip poses it.
pub fn evaluate_clip_pose_at(
    world: &World,
    assets: &AssetStorage,
    entity: Entity,
    skeleton_id: SkeletonId,
    time: f32,
) -> Option<SkeletonPose> {
    let skeleton = assets.get_skeleton_by_skeleton_id(skeleton_id)?;
    let clip_library = world.get_resource::<ClipLibrary>()?;
    let animator = world.get_component::<Animator>(entity)?;
    world.get_component::<ClipSchedule>(entity)?;
    let animator_at_time = Animator {
        time,
        ..animator.clone()
    };

    let layers = collect_active_instances(world, &clip_library, entity, &animator_at_time);
    if layers.is_empty() {
        return None;
    }

    Some(blend_layers(skeleton, &layers, animator.looping, assets))
}

/// Composes the layers bottom track first over the rest pose.
fn blend_layers(
    skeleton: &Skeleton,
    layers: &[ActiveInstanceInfo],
    looping: bool,
    assets: &AssetStorage,
) -> SkeletonPose {
    let rest_pose = create_pose_from_rest(skeleton);

    let mut pose = rest_pose.clone();
    for layer in layers {
        let Some(clip_asset) = assets.animation_clips.get(&layer.asset_id) else {
            continue;
        };

        let mut layer_pose = rest_pose.clone();
        sample_clip_to_pose(
            &clip_asset.clip,
            layer.local_time,
            skeleton,
            &mut layer_pose,
            looping,
        );

        pose = match layer.blend_mode {
            BlendMode::Override if layer.influence >= 1.0 => layer_pose,
            BlendMode::Override => blend_poses_override(&pose, &layer_pose, layer.influence),
            BlendMode::Additive => {
                blend_poses_additive(&pose, &layer_pose, &rest_pose, layer.influence)
            }
        };
    }

    pose
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::SkeletonAsset;
    use crate::ecs::resource::{BakedHumanoidClips, TimelineState};
    use crate::ecs::systems::humanoid_rig_systems::{
        build_humanoid_rig, copy_test_humanoid_fixture, set_test_model_rig, test_humanoid_world,
    };
    use crate::ecs::systems::model_load_systems::find_active_model_entity;
    use crate::ecs::systems::{
        clip_library_register_and_activate, clip_schedule_add_instance,
        clip_schedule_place_instance, refresh_baked_humanoid_clips,
    };
    use thyllore_anim_core::compute_pose_global_transforms;
    use thyllore_anim_core::editable::{curve_add_keyframe, EditableAnimationClip};

    const SKELETON: SkeletonId = 3;
    const ROOT_BONE: usize = 0;

    fn one_bone_model(world: &mut World, assets: &mut AssetStorage) -> Entity {
        let mut skeleton = Skeleton::new("model");
        skeleton.id = SKELETON;
        skeleton.add_bone("root", None);
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: SKELETON,
            skeleton,
        });

        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        let model = world.spawn();
        world.insert_component(model, Animator::new());
        world.insert_component(model, ClipSchedule::new());
        model
    }

    fn register_root_slide(world: &mut World, assets: &mut AssetStorage) -> u64 {
        let mut clip = EditableAnimationClip::new(0);
        let track = clip.add_track(ROOT_BONE as u32, "root".to_string());
        curve_add_keyframe(&mut track.translation_x, 0.0, 0.0);
        curve_add_keyframe(&mut track.translation_x, 2.0, 2.0);
        clip.duration = 2.0;

        clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            assets,
            "slide",
            clip,
        )
    }

    #[test]
    fn clip_pose_reads_the_clip_at_the_time_its_instance_plays() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        let model = one_bone_model(&mut world, &mut assets);
        let clip_id = register_root_slide(&mut world, &mut assets);
        let schedule = world
            .get_component_mut::<ClipSchedule>(model)
            .expect("the model has a schedule");
        clip_schedule_place_instance(schedule, clip_id, 1.0, 2.0);

        let pose = evaluate_clip_pose_at(&world, &assets, model, SKELETON, 2.0)
            .expect("the model is posed");

        assert!((pose.bone_poses[ROOT_BONE].translation.x - 1.0).abs() < 1e-4);
    }

    #[test]
    fn model_without_a_schedule_has_no_clip_pose() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        let model = one_bone_model(&mut world, &mut assets);
        world.remove_component::<ClipSchedule>(model);

        assert!(evaluate_clip_pose_at(&world, &assets, model, SKELETON, 0.0).is_none());
    }

    #[test]
    fn model_with_an_empty_schedule_has_no_clip_pose() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        let model = one_bone_model(&mut world, &mut assets);

        assert!(evaluate_clip_pose_at(&world, &assets, model, SKELETON, 0.0).is_none());
    }

    #[test]
    fn clip_pose_of_a_humanoid_model_is_baked_onto_its_bones() {
        const NORMALISED_HIPS_RISE: f32 = 0.2;
        let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
        let (fbx_path, _) = copy_test_humanoid_fixture(temp_dir.path());
        let (mut world, mut assets) = test_humanoid_world(&fbx_path);
        let model = find_active_model_entity(&world).expect("the fixture holds a model");
        let skeleton = crate::ecs::systems::find_model_skeleton(&world, &assets, model)
            .expect("the fixture holds a skeleton")
            .clone();
        let rig = build_humanoid_rig(&fbx_path, &skeleton, None).expect("the fixture has a rig");
        let hips_bone = rig.track_bones["Hips"];
        let hips_height = rig.context.hips_height;
        set_test_model_rig(&mut world, Some(rig));
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        world.insert_resource(BakedHumanoidClips::default());
        world.insert_component(model, Animator::new());
        world.insert_component(
            model,
            crate::ecs::component::AnimationMeta {
                animation_type: crate::ecs::resource::AnimationType::Skeletal,
                node_animation_scale: 1.0,
            },
        );

        let mut clip = EditableAnimationClip::new(0);
        let track = clip.add_track(hips_bone, "Hips".to_string());
        curve_add_keyframe(&mut track.translation_y, 0.0, NORMALISED_HIPS_RISE);
        clip.duration = 1.0;
        let clip_id = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            "rise",
            clip,
        );
        let mut schedule = ClipSchedule::new();
        clip_schedule_add_instance(&mut schedule, clip_id, 1.0);
        world.insert_component(model, schedule);
        refresh_baked_humanoid_clips(&mut world, &mut assets);

        let pose = evaluate_clip_pose_at(&world, &assets, model, skeleton.id, 0.0)
            .expect("the model is posed");

        let hips_height_of = |pose: &SkeletonPose| {
            compute_pose_global_transforms(&skeleton, pose)[hips_bone as usize]
                .w_axis
                .y
        };
        let rise = hips_height_of(&pose) - hips_height_of(&create_pose_from_rest(&skeleton));
        assert!((rise - NORMALISED_HIPS_RISE * hips_height).abs() < 1e-4);
    }
}
