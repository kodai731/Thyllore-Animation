use std::rc::Rc;

use glam::{Mat4, Vec3};

use crate::asset::AssetStorage;
use crate::ecs::component::{
    ClipSchedule, ConstraintSet, SpringBake, SpringBakeSource, SpringBoneSetup,
};
use crate::ecs::resource::{ClipLibrary, SpringBoneState, TimelineState};
use crate::ecs::world::{Entity, World};
use crate::hooks::entity_removal::{KeptComponent, KeptComponentHook};
use crate::hooks::model_load::LoadedModel;
use thyllore_anim_core::editable::{curve_add_keyframe, EditableAnimationClip, SourceClipId};
use thyllore_anim_core::spring_bone::{
    collect_affected_bone_ids, spring_bone_initialize, spring_bone_update,
    spring_bone_write_back_to_pose, SpringSimulation, SpringSpace, SpringTailSample,
};
use thyllore_anim_core::{AnimationClip, BoneId, Skeleton};
use thyllore_math_core::quaternion_to_euler_degrees;

use super::constraint_solve_systems::apply_constraints;
use super::skeleton_pose_systems::sample_clip_to_pose;
use thyllore_anim_core::{compute_pose_global_transforms, create_pose_from_rest};

pub struct BakeConfig {
    pub start_time: f32,
    pub end_time: f32,
    pub sample_rate: f32,
    pub space: SpringSpace,
}

impl Default for BakeConfig {
    fn default() -> Self {
        Self {
            start_time: 0.0,
            end_time: 1.0,
            sample_rate: 30.0,
            space: SpringSpace::IDENTITY,
        }
    }
}

pub struct BakeResult {
    pub clip: EditableAnimationClip,
    pub baked_bone_ids: Vec<BoneId>,
}

pub fn spring_bone_bake(
    config: &BakeConfig,
    setup: &SpringBoneSetup,
    skeleton: &Skeleton,
    base_clip: &AnimationClip,
    constraints: Option<&ConstraintSet>,
    looping: bool,
) -> BakeResult {
    let affected_ids = collect_affected_bone_ids(setup);
    if affected_ids.is_empty() {
        return BakeResult {
            clip: EditableAnimationClip::new(0, "spring_baked".to_string()),
            baked_bone_ids: Vec::new(),
        };
    }

    let mut pose = create_pose_from_rest(skeleton);
    let mut globals = compute_pose_global_transforms(skeleton, &pose);
    let mut sb_state = spring_bone_initialize(setup, skeleton, &globals, config.space);

    let mut editable = EditableAnimationClip::new(0, format!("{}_spring_baked", base_clip.name));

    for &bone_id in &affected_ids {
        let bone_name = skeleton
            .get_bone(bone_id)
            .map(|b| b.name.clone())
            .unwrap_or_else(|| format!("Bone_{}", bone_id));
        editable.add_track(bone_id, bone_name);
    }

    let frame_count = ((config.end_time - config.start_time) * config.sample_rate) as usize + 1;
    let dt = 1.0 / config.sample_rate;

    for frame_index in 0..frame_count {
        let sample_time = config.start_time + frame_index as f32 * dt;

        step_spring_frame(
            &mut pose,
            base_clip,
            sample_time,
            skeleton,
            looping,
            constraints,
            &mut sb_state,
            &mut globals,
            setup,
            &affected_ids,
            dt,
            config.space,
        );

        capture_rotation_keyframes(&pose, sample_time, &affected_ids, &mut editable);
    }

    editable.duration = config.end_time - config.start_time;

    BakeResult {
        clip: editable,
        baked_bone_ids: affected_ids,
    }
}

pub fn simulate_spring_tails(
    config: &BakeConfig,
    setup: &SpringBoneSetup,
    skeleton: &Skeleton,
    base_clip: &AnimationClip,
    constraints: Option<&ConstraintSet>,
    looping: bool,
) -> Vec<SpringTailSample> {
    let mut samples = Vec::new();

    for_each_spring_frame(
        config,
        setup,
        skeleton,
        base_clip,
        constraints,
        looping,
        |frame_index, sb_state, _| {
            samples.extend(collect_tail_samples(frame_index, setup, sb_state, skeleton));
        },
    );

    samples
}

pub fn simulate_skinned_positions(
    config: &BakeConfig,
    setup: &SpringBoneSetup,
    skeleton: &Skeleton,
    base_clip: &AnimationClip,
    constraints: Option<&ConstraintSet>,
    looping: bool,
    skin: &thyllore_model_core::SkinData,
) -> Vec<Vec<Vec3>> {
    let mut frames = Vec::with_capacity(count_bake_frames(config));

    for_each_spring_frame(
        config,
        setup,
        skeleton,
        base_clip,
        constraints,
        looping,
        |_, _, globals| {
            let mut positions = skin.base_positions.clone();
            let mut normals = skin.base_normals.clone();
            thyllore_model_core::apply_skinning(
                skin,
                globals,
                skeleton,
                &mut positions,
                &mut normals,
            );
            frames.push(positions);
        },
    );

    frames
}

fn count_bake_frames(config: &BakeConfig) -> usize {
    ((config.end_time - config.start_time) * config.sample_rate) as usize + 1
}

fn for_each_spring_frame(
    config: &BakeConfig,
    setup: &SpringBoneSetup,
    skeleton: &Skeleton,
    base_clip: &AnimationClip,
    constraints: Option<&ConstraintSet>,
    looping: bool,
    mut visit_frame: impl FnMut(usize, &SpringSimulation, &[Mat4]),
) {
    let mut pose = create_pose_from_rest(skeleton);
    let mut globals = compute_pose_global_transforms(skeleton, &pose);
    let mut sb_state = spring_bone_initialize(setup, skeleton, &globals, config.space);

    let dt = 1.0 / config.sample_rate;

    for frame_index in 0..count_bake_frames(config) {
        let sample_time = config.start_time + frame_index as f32 * dt;

        step_spring_frame(
            &mut pose,
            base_clip,
            sample_time,
            skeleton,
            looping,
            constraints,
            &mut sb_state,
            &mut globals,
            setup,
            &[],
            dt,
            config.space,
        );

        visit_frame(frame_index, &sb_state, &globals);
    }
}

fn collect_tail_samples(
    frame: usize,
    setup: &SpringBoneSetup,
    state: &SpringSimulation,
    skeleton: &Skeleton,
) -> Vec<SpringTailSample> {
    let mut samples = Vec::new();
    for (chain, chain_state) in setup
        .chains
        .iter()
        .filter(|c| c.enabled)
        .zip(state.chain_states.iter())
    {
        for (j, joint) in chain.joints.iter().enumerate() {
            let Some(joint_state) = chain_state.joint_states.get(j) else {
                continue;
            };
            let bone_name = skeleton
                .get_bone(joint.bone_id)
                .map(|b| b.name.clone())
                .unwrap_or_else(|| format!("Bone_{}", joint.bone_id));
            samples.push(SpringTailSample {
                frame,
                chain: chain.name.clone(),
                bone: bone_name,
                position: joint_state.current_tail,
            });
        }
    }
    samples
}

fn step_spring_frame(
    pose: &mut thyllore_anim_core::SkeletonPose,
    base_clip: &AnimationClip,
    sample_time: f32,
    skeleton: &Skeleton,
    looping: bool,
    constraints: Option<&ConstraintSet>,
    sb_state: &mut SpringSimulation,
    globals: &mut Vec<Mat4>,
    setup: &SpringBoneSetup,
    affected_ids: &[BoneId],
    dt: f32,
    space: SpringSpace,
) {
    *pose = create_pose_from_rest(skeleton);
    sample_clip_to_pose(base_clip, sample_time, skeleton, pose, looping);

    if let Some(cs) = constraints {
        apply_constraints(cs, skeleton, pose);
    }

    *globals = compute_pose_global_transforms(skeleton, pose);

    spring_bone_update(setup, sb_state, skeleton, globals, pose, dt, space);
    spring_bone_write_back_to_pose(skeleton, globals, pose, affected_ids);
}

pub fn merge_bake_into_clip(
    target: &mut EditableAnimationClip,
    bake_result: &BakeResult,
    skeleton: &Skeleton,
) {
    for &bone_id in &bake_result.baked_bone_ids {
        let Some(source_track) = bake_result.clip.get_track(bone_id) else {
            continue;
        };

        let track = if target.tracks.contains_key(&bone_id) {
            let t = target
                .tracks
                .get_mut(&bone_id)
                .expect("bone_id verified in target.tracks by contains_key check above");
            t.rotation_x.keyframes.clear();
            t.rotation_y.keyframes.clear();
            t.rotation_z.keyframes.clear();
            t
        } else {
            let bone_name = skeleton
                .get_bone(bone_id)
                .map(|b| b.name.clone())
                .unwrap_or_else(|| format!("Bone_{}", bone_id));
            target.add_track(bone_id, bone_name)
        };

        for kf in &source_track.rotation_x.keyframes {
            curve_add_keyframe(&mut track.rotation_x, kf.time, kf.value);
        }
        for kf in &source_track.rotation_y.keyframes {
            curve_add_keyframe(&mut track.rotation_y, kf.time, kf.value);
        }
        for kf in &source_track.rotation_z.keyframes {
            curve_add_keyframe(&mut track.rotation_z, kf.time, kf.value);
        }
    }
}

pub fn clear_baked_tracks(clip: &mut EditableAnimationClip, baked_bone_ids: &[BoneId]) {
    for &bone_id in baked_bone_ids {
        if let Some(track) = clip.tracks.get_mut(&bone_id) {
            track.rotation_x.keyframes.clear();
            track.rotation_y.keyframes.clear();
            track.rotation_z.keyframes.clear();
        }
    }
}

fn capture_rotation_keyframes(
    pose: &thyllore_anim_core::SkeletonPose,
    time: f32,
    affected_ids: &[BoneId],
    clip: &mut EditableAnimationClip,
) {
    for &bone_id in affected_ids {
        let idx = bone_id as usize;
        if idx >= pose.bone_poses.len() {
            continue;
        }

        let euler = quaternion_to_euler_degrees(&pose.bone_poses[idx].rotation);

        if let Some(track) = clip.tracks.get_mut(&bone_id) {
            curve_add_keyframe(&mut track.rotation_x, time, euler.x);
            curve_add_keyframe(&mut track.rotation_y, time, euler.y);
            curve_add_keyframe(&mut track.rotation_z, time, euler.z);
        }
    }
}

/// Swaps the clip the model's first instance plays; other models that play `from` keep it.
pub fn replace_first_scheduled_clip(
    world: &mut World,
    model_entity: Entity,
    from: SourceClipId,
    to: SourceClipId,
) -> bool {
    let first_instance = world
        .get_component_mut::<ClipSchedule>(model_entity)
        .and_then(|schedule| schedule.instances.first_mut())
        .filter(|instance| instance.source_id == from);
    let Some(first_instance) = first_instance else {
        return false;
    };

    first_instance.source_id = to;
    true
}

fn unschedule_clip(world: &mut World, model_entity: Entity, clip_id: SourceClipId) {
    if let Some(schedule) = world.get_component_mut::<ClipSchedule>(model_entity) {
        schedule
            .instances
            .retain(|instance| instance.source_id != clip_id);
    }
}

/// Takes the model back to the clip its bake was made from and to the realtime simulation.
pub fn discard_spring_bake(world: &mut World, model_entity: Entity) {
    let Some(bake) = world.get_component::<SpringBake>(model_entity).cloned() else {
        return;
    };
    world.remove_component::<SpringBake>(model_entity);
    if let Some(mut spring_state) = world.get_resource_mut::<SpringBoneState>() {
        spring_state.simulations.remove(&model_entity);
    }

    let source_clip_id = match bake.source {
        SpringBakeSource::Clip(source_clip_id) => Some(source_clip_id),
        SpringBakeSource::ReleasedModelClip { .. } => None,
    };
    match source_clip_id {
        Some(source_clip_id) => {
            replace_first_scheduled_clip(world, model_entity, bake.baked_clip_id, source_clip_id);
        }
        None => unschedule_clip(world, model_entity, bake.baked_clip_id),
    }
    world
        .resource_mut::<ClipLibrary>()
        .remove(bake.baked_clip_id);

    let mut timeline_state = world.resource_mut::<TimelineState>();
    if timeline_state.current_clip_id == Some(bake.baked_clip_id) {
        timeline_state.current_clip_id = source_clip_id;
    }

    log!(
        "Discarded spring bone bake of model {:?}, restored original clip",
        model_entity
    );
}

/// The model's schedule as it plays once an untouched bake left with its clip: back on the clip the
/// bake was made from. `None` when the model's schedule holds no such bake.
pub fn schedule_without_untouched_bake(
    world: &World,
    model_entity: Entity,
) -> Option<ClipSchedule> {
    let bake = world.get_component::<SpringBake>(model_entity)?;
    if !world
        .resource::<ClipLibrary>()
        .is_unedited_bake_clip(bake.baked_clip_id)
    {
        return None;
    }

    let mut schedule = world.get_component::<ClipSchedule>(model_entity)?.clone();
    match bake.source {
        SpringBakeSource::Clip(source_clip_id) => {
            for instance in &mut schedule.instances {
                if instance.source_id == bake.baked_clip_id {
                    instance.source_id = source_clip_id;
                }
            }
        }
        SpringBakeSource::ReleasedModelClip { .. } => schedule
            .instances
            .retain(|instance| instance.source_id != bake.baked_clip_id),
    }
    Some(schedule)
}

/// A model that leaves the scene takes the clip of its bake with it, unless the user edited that clip.
pub fn release_untouched_spring_bake(
    world: &mut World,
    model_entity: Entity,
) -> Option<SourceClipId> {
    let baked_clip_id = world
        .get_component::<SpringBake>(model_entity)
        .map(|bake| bake.baked_clip_id)?;
    if !world
        .resource::<ClipLibrary>()
        .is_unedited_bake_clip(baked_clip_id)
    {
        return None;
    }

    world.remove_component::<SpringBake>(model_entity);
    world.resource_mut::<ClipLibrary>().remove(baked_clip_id);
    Some(baked_clip_id)
}

/// The model whose bone ids a clip holds by construction: the one whose file brought it or that baked it.
pub fn find_clip_model(world: &World, clip_id: SourceClipId) -> Option<Entity> {
    let clip_owner = world
        .get_resource::<ClipLibrary>()
        .and_then(|library| library.model_clip_owner(clip_id));

    clip_owner.or_else(|| {
        world
            .iter_components::<SpringBake>()
            .find(|(_, bake)| bake.baked_clip_id == clip_id)
            .map(|(model_entity, _)| model_entity)
    })
}

/// Before a model's clips are released, a bake made from one of them keeps that clip by its place
/// among those of its name.
pub fn release_spring_bake_source(world: &mut World, model_entity: Entity) {
    let Some(source) = world
        .get_component::<SpringBake>(model_entity)
        .map(|bake| bake.source.clone())
    else {
        return;
    };

    let released_source = name_bake_source_for_release(world, model_entity, &source);
    if let Some(bake) = world.get_component_mut::<SpringBake>(model_entity) {
        bake.source = released_source;
    }
}

/// A source the model's own file brought is named as the load that follows finds it again.
fn name_bake_source_for_release(
    world: &World,
    model_entity: Entity,
    source: &SpringBakeSource,
) -> SpringBakeSource {
    let SpringBakeSource::Clip(source_clip_id) = source else {
        return source.clone();
    };
    let released_source = world.get_resource::<ClipLibrary>().and_then(|library| {
        let is_released_with_model =
            library.model_clip_owner(*source_clip_id) == Some(model_entity);
        if !is_released_with_model {
            return None;
        }

        Some(SpringBakeSource::ReleasedModelClip {
            clip_name: library.get(*source_clip_id)?.name.clone(),
            same_name_position: library.same_name_position(*source_clip_id)?,
        })
    });

    released_source.unwrap_or_else(|| source.clone())
}

/// The bake of a clip the user edited, which stays in the library when its model is removed; the
/// bake of an untouched clip leaves with that clip.
fn keep_edited_spring_bake(world: &World, model_entity: Entity) -> Option<Rc<dyn KeptComponent>> {
    let bake = world.get_component::<SpringBake>(model_entity)?;
    let is_untouched = world
        .get_resource::<ClipLibrary>()?
        .is_unedited_bake_clip(bake.baked_clip_id);
    if is_untouched {
        return None;
    }

    Some(Rc::new(SpringBake {
        source: name_bake_source_for_release(world, model_entity, &bake.source),
        ..bake.clone()
    }))
}

inventory::submit! {
    KeptComponentHook {
        keep: keep_edited_spring_bake,
    }
}

/// A model an undo brought back holds its bake again; the baked clip can have left the library since.
fn forget_bake_of_missing_clip(world: &mut World, model_entity: Entity) {
    let is_clip_missing = world
        .get_component::<SpringBake>(model_entity)
        .is_some_and(|bake| {
            world
                .resource::<ClipLibrary>()
                .get(bake.baked_clip_id)
                .is_none()
        });
    if is_clip_missing {
        world.remove_component::<SpringBake>(model_entity);
    }
}

/// A reload brings the model's clips back under new ids: its bake follows the clip at the same place
/// among those of its name, or ends.
fn rebind_spring_bake_source(world: &mut World, model_entity: Entity) {
    let Some(SpringBakeSource::ReleasedModelClip {
        clip_name,
        same_name_position,
    }) = world
        .get_component::<SpringBake>(model_entity)
        .map(|bake| bake.source.clone())
    else {
        return;
    };

    let reloaded_clip_id = world.resource::<ClipLibrary>().find_model_clip_at(
        model_entity,
        &clip_name,
        same_name_position,
    );
    match (
        reloaded_clip_id,
        world.get_component_mut::<SpringBake>(model_entity),
    ) {
        (Some(reloaded_clip_id), Some(bake)) => {
            bake.source = SpringBakeSource::Clip(reloaded_clip_id);
        }
        _ => {
            msg_warn!(
                "Spring bone bake discarded: the reloaded model has no clip named {}",
                clip_name
            );
            discard_spring_bake(world, model_entity);
        }
    }
}

fn rebind_spring_bake_of_loaded_model(
    world: &mut World,
    _assets: &AssetStorage,
    loaded: &LoadedModel,
) {
    forget_bake_of_missing_clip(world, loaded.entity);
    rebind_spring_bake_source(world, loaded.entity);
}

crate::model_load_hook!("spring_bake", Rig, rebind_spring_bake_of_loaded_model);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::{SpringBoneSetup, SpringChain, SpringJointParam};
    use glam::{Mat4, Vec3};
    use thyllore_anim_core::spring_bone::{
        JointForce, SpringCollisionMode, SpringForceModel, VrmJointForce,
    };
    use thyllore_anim_core::{AnimationClip, Bone, Skeleton};

    fn create_test_skeleton() -> Skeleton {
        let bones = vec![
            Bone {
                id: 0,
                name: "Root".to_string(),
                parent_id: None,
                children: vec![1],
                local_transform: Mat4::from_translation(Vec3::new(0.0, 0.0, 0.0)),
                ..Default::default()
            },
            Bone {
                id: 1,
                name: "Spring".to_string(),
                parent_id: Some(0),
                children: vec![2],
                local_transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
                ..Default::default()
            },
            Bone {
                id: 2,
                name: "SpringTip".to_string(),
                parent_id: Some(1),
                children: vec![],
                local_transform: Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0)),
                ..Default::default()
            },
        ];

        let mut bone_name_to_id = std::collections::HashMap::new();
        for bone in &bones {
            bone_name_to_id.insert(bone.name.clone(), bone.id);
        }

        Skeleton {
            id: 0,
            name: "TestSkeleton".to_string(),
            bones,
            bone_name_to_id,
            root_bone_ids: vec![0],
            root_transform: Mat4::IDENTITY,
        }
    }

    fn create_test_setup() -> SpringBoneSetup {
        SpringBoneSetup {
            chains: vec![SpringChain {
                id: 0,
                name: "TestChain".to_string(),
                joints: vec![SpringJointParam {
                    bone_id: 1,
                    force: JointForce::Vrm(VrmJointForce {
                        stiffness: 1.0,
                        gravity_power: 0.0,
                    }),
                    gravity_dir: Vec3::new(0.0, -1.0, 0.0),
                    drag_force: 1.0,
                    hit_radius: 0.0,
                }],
                collider_group_ids: vec![],
                center_bone_id: None,
                tail_bone_id: None,
                enabled: true,
                origin: Default::default(),
                rest_clearance: Default::default(),
            }],
            colliders: vec![],
            collider_groups: vec![],
            next_chain_id: 1,
            next_collider_id: 0,
            next_group_id: 0,
            collision_mode: SpringCollisionMode::VrmCompatible,
            new_joint_force_model: SpringForceModel::Vrm,
        }
    }

    fn scale_skeleton_lengths(skeleton: &Skeleton, factor: f32) -> Skeleton {
        let mut scaled = skeleton.clone();
        for bone in &mut scaled.bones {
            bone.local_transform.w_axis.x *= factor;
            bone.local_transform.w_axis.y *= factor;
            bone.local_transform.w_axis.z *= factor;
        }
        scaled
    }

    #[test]
    fn tails_are_scale_invariant_when_the_space_matches_the_skeleton_units() {
        let unit_skeleton = create_test_skeleton();
        let centimetre_skeleton = scale_skeleton_lengths(&unit_skeleton, 100.0);
        let mut setup = create_test_setup();
        setup.chains[0].joints[0] = SpringJointParam {
            bone_id: 1,
            force: JointForce::Vrm(VrmJointForce {
                stiffness: 0.5,
                gravity_power: 1.0,
            }),
            drag_force: 0.4,
            gravity_dir: Vec3::new(1.0, 0.0, 0.0),
            hit_radius: 0.0,
        };
        let clip = AnimationClip::new("test");

        let unit_config = BakeConfig {
            start_time: 0.0,
            end_time: 1.0,
            sample_rate: 30.0,
            space: SpringSpace::IDENTITY,
        };
        let centimetre_config = BakeConfig {
            space: SpringSpace::from_world_scale(0.01).expect("valid scale"),
            ..unit_config
        };

        let unit_tails =
            simulate_spring_tails(&unit_config, &setup, &unit_skeleton, &clip, None, false);
        let centimetre_tails = simulate_spring_tails(
            &centimetre_config,
            &setup,
            &centimetre_skeleton,
            &clip,
            None,
            false,
        );

        assert_eq!(unit_tails.len(), centimetre_tails.len());
        let bent = unit_tails
            .iter()
            .any(|sample| sample.position.x.abs() > 0.1);
        assert!(bent, "gravity must visibly bend the chain in the test");
        for (unit, centimetre) in unit_tails.iter().zip(&centimetre_tails) {
            let rescaled = centimetre.position * 0.01;
            let error = (rescaled - unit.position).length();
            assert!(
                error < 1e-4,
                "frame {} bone {}: unit {:?} vs rescaled {:?}",
                unit.frame,
                unit.bone,
                unit.position,
                rescaled
            );
        }
    }

    #[test]
    fn test_bake_frame_count() {
        let skeleton = create_test_skeleton();
        let setup = create_test_setup();
        let clip = AnimationClip::new("test");

        let config = BakeConfig {
            start_time: 0.0,
            end_time: 1.0,
            sample_rate: 30.0,
            space: SpringSpace::IDENTITY,
        };

        let result = spring_bone_bake(&config, &setup, &skeleton, &clip, None, false);

        let track = result.clip.get_track(1).unwrap();
        assert_eq!(track.rotation_x.keyframes.len(), 31);
        assert_eq!(track.rotation_y.keyframes.len(), 31);
        assert_eq!(track.rotation_z.keyframes.len(), 31);
    }

    #[test]
    fn test_bake_empty_chains() {
        let skeleton = create_test_skeleton();
        let setup = SpringBoneSetup {
            chains: vec![],
            colliders: vec![],
            collider_groups: vec![],
            next_chain_id: 0,
            next_collider_id: 0,
            next_group_id: 0,
            collision_mode: SpringCollisionMode::VrmCompatible,
            new_joint_force_model: SpringForceModel::Vrm,
        };
        let clip = AnimationClip::new("test");

        let config = BakeConfig {
            start_time: 0.0,
            end_time: 1.0,
            sample_rate: 30.0,
            space: SpringSpace::IDENTITY,
        };

        let result = spring_bone_bake(&config, &setup, &skeleton, &clip, None, false);

        assert!(result.baked_bone_ids.is_empty());
        assert!(result.clip.tracks.is_empty());
    }

    #[test]
    fn test_bake_stiff_spring_preserves_rotation() {
        let skeleton = create_test_skeleton();
        let setup = create_test_setup();
        let clip = AnimationClip::new("test");

        let config = BakeConfig {
            start_time: 0.0,
            end_time: 0.1,
            sample_rate: 30.0,
            space: SpringSpace::IDENTITY,
        };

        let result = spring_bone_bake(&config, &setup, &skeleton, &clip, None, false);

        let track = result.clip.get_track(1).unwrap();
        for kf in &track.rotation_x.keyframes {
            assert!(
                kf.value.abs() < 5.0,
                "rotation_x deviated too much: {}",
                kf.value
            );
        }
        for kf in &track.rotation_z.keyframes {
            assert!(
                kf.value.abs() < 5.0,
                "rotation_z deviated too much: {}",
                kf.value
            );
        }
    }

    #[test]
    fn test_simulate_spring_tails_count() {
        let skeleton = create_test_skeleton();
        let setup = create_test_setup();
        let clip = AnimationClip::new("test");

        let config = BakeConfig {
            start_time: 0.0,
            end_time: 0.1,
            sample_rate: 30.0,
            space: SpringSpace::IDENTITY,
        };

        let samples = simulate_spring_tails(&config, &setup, &skeleton, &clip, None, false);

        let frame_count = ((config.end_time - config.start_time) * config.sample_rate) as usize + 1;
        let joint_count: usize = setup
            .chains
            .iter()
            .filter(|c| c.enabled)
            .map(|c| c.joints.len())
            .sum();
        assert_eq!(samples.len(), frame_count * joint_count);
    }

    #[test]
    fn test_simulate_spring_tails_disabled_chain_at_start() {
        let skeleton = create_test_skeleton();
        let setup_with_disabled = SpringBoneSetup {
            chains: vec![
                SpringChain {
                    id: 0,
                    name: "DisabledChain".to_string(),
                    joints: vec![SpringJointParam {
                        bone_id: 1,
                        force: JointForce::Vrm(VrmJointForce {
                            stiffness: 1.0,
                            gravity_power: 0.0,
                        }),
                        gravity_dir: Vec3::new(0.0, -1.0, 0.0),
                        drag_force: 1.0,
                        hit_radius: 0.0,
                    }],
                    collider_group_ids: vec![],
                    center_bone_id: None,
                    tail_bone_id: None,
                    enabled: false,
                    origin: Default::default(),
                    rest_clearance: Default::default(),
                },
                SpringChain {
                    id: 1,
                    name: "EnabledChain".to_string(),
                    joints: vec![SpringJointParam {
                        bone_id: 1,
                        force: JointForce::Vrm(VrmJointForce {
                            stiffness: 1.0,
                            gravity_power: 0.0,
                        }),
                        gravity_dir: Vec3::new(0.0, -1.0, 0.0),
                        drag_force: 1.0,
                        hit_radius: 0.0,
                    }],
                    collider_group_ids: vec![],
                    center_bone_id: None,
                    tail_bone_id: None,
                    enabled: true,
                    origin: Default::default(),
                    rest_clearance: Default::default(),
                },
            ],
            colliders: vec![],
            collider_groups: vec![],
            next_chain_id: 2,
            next_collider_id: 0,
            next_group_id: 0,
            collision_mode: SpringCollisionMode::VrmCompatible,
            new_joint_force_model: SpringForceModel::Vrm,
        };

        let setup_enabled_only = create_test_setup();
        let clip = AnimationClip::new("test");

        let config = BakeConfig {
            start_time: 0.0,
            end_time: 0.1,
            sample_rate: 30.0,
            space: SpringSpace::IDENTITY,
        };

        let samples_with_disabled =
            simulate_spring_tails(&config, &setup_with_disabled, &skeleton, &clip, None, false);
        let samples_enabled_only =
            simulate_spring_tails(&config, &setup_enabled_only, &skeleton, &clip, None, false);

        for s in &samples_with_disabled {
            assert_eq!(s.chain, "EnabledChain");
        }

        assert_eq!(samples_with_disabled.len(), samples_enabled_only.len());
        for (a, b) in samples_with_disabled
            .iter()
            .zip(samples_enabled_only.iter())
        {
            assert!((a.position.x - b.position.x).abs() < 1e-6);
            assert!((a.position.y - b.position.y).abs() < 1e-6);
            assert!((a.position.z - b.position.z).abs() < 1e-6);
        }
    }

    mod bake_state {
        use super::super::*;
        use crate::ecs::systems::{clip_library_register_and_activate, clip_schedule_add_instance};

        fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
            let clip = EditableAnimationClip::new(0, name.to_string());
            clip_library_register_and_activate(
                &mut world.resource_mut::<ClipLibrary>(),
                assets,
                clip,
            )
        }

        fn spawn_model_playing(world: &mut World, clip_id: SourceClipId) -> Entity {
            let model_entity = world.spawn();
            let mut schedule = ClipSchedule::new();
            clip_schedule_add_instance(&mut schedule, clip_id, 1.0);
            world.insert_component(model_entity, schedule);
            model_entity
        }

        fn first_scheduled_clip(world: &World, model_entity: Entity) -> Option<SourceClipId> {
            world
                .get_component::<ClipSchedule>(model_entity)?
                .instances
                .first()
                .map(|instance| instance.source_id)
        }

        fn world_with_bake_resources() -> World {
            let mut world = World::new();
            world.insert_resource(ClipLibrary::default());
            world.insert_resource(TimelineState::new());
            world.insert_resource(SpringBoneState::default());
            world
        }

        fn bake_source(world: &World, model_entity: Entity) -> Option<SpringBakeSource> {
            world
                .get_component::<SpringBake>(model_entity)
                .map(|bake| bake.source.clone())
        }

        /// A model that plays the bake of the clip named `take` its own file brought.
        fn spawn_model_with_baked_model_clip(
            world: &mut World,
            assets: &mut AssetStorage,
        ) -> (Entity, SourceClipId) {
            let original_clip_id = register_clip(world, assets, "take");
            let baked_clip_id = register_clip(world, assets, "take_spring_baked");
            let baked_model = spawn_model_playing(world, baked_clip_id);
            {
                let mut library = world.resource_mut::<ClipLibrary>();
                library.adopt_clip_of_model(original_clip_id, baked_model);
                library.adopt_bake_clip(baked_clip_id);
            }
            world.insert_component(
                baked_model,
                SpringBake {
                    baked_clip_id,
                    source: SpringBakeSource::Clip(original_clip_id),
                    baked_bone_ids: Vec::new(),
                },
            );
            world.resource_mut::<TimelineState>().current_clip_id = Some(baked_clip_id);

            (baked_model, baked_clip_id)
        }

        fn reload_clips(world: &mut World, assets: &mut AssetStorage, model: Entity, name: &str) {
            release_spring_bake_source(world, model);
            world
                .resource_mut::<ClipLibrary>()
                .release_model_clips(model);

            let reloaded_clip_id = register_clip(world, assets, name);
            world
                .resource_mut::<ClipLibrary>()
                .adopt_clip_of_model(reloaded_clip_id, model);
            rebind_spring_bake_source(world, model);
        }

        fn find_clip_named(world: &World, name: &str) -> Option<SourceClipId> {
            world.resource::<ClipLibrary>().find_source_by_name(name)
        }

        #[test]
        fn a_bake_swaps_the_clip_of_its_model_only() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let shared_clip_id = register_clip(&world, &mut assets, "shared");
            let baked_clip_id = register_clip(&world, &mut assets, "shared_spring_baked");
            let baked_model = spawn_model_playing(&mut world, shared_clip_id);
            let other_model = spawn_model_playing(&mut world, shared_clip_id);

            let is_scheduled = replace_first_scheduled_clip(
                &mut world,
                baked_model,
                shared_clip_id,
                baked_clip_id,
            );

            assert!(is_scheduled);
            assert_eq!(
                first_scheduled_clip(&world, baked_model),
                Some(baked_clip_id)
            );
            assert_eq!(
                first_scheduled_clip(&world, other_model),
                Some(shared_clip_id)
            );
        }

        #[test]
        fn discarding_one_bake_keeps_the_bake_of_another_model() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let original_clip_id = register_clip(&world, &mut assets, "take");
            let first_baked_clip_id = register_clip(&world, &mut assets, "take_spring_baked");
            let second_baked_clip_id = register_clip(&world, &mut assets, "take_spring_baked");
            let first_model = spawn_model_playing(&mut world, first_baked_clip_id);
            let second_model = spawn_model_playing(&mut world, second_baked_clip_id);
            for (model_entity, baked_clip_id) in [
                (first_model, first_baked_clip_id),
                (second_model, second_baked_clip_id),
            ] {
                world.insert_component(
                    model_entity,
                    SpringBake {
                        baked_clip_id,
                        source: SpringBakeSource::Clip(original_clip_id),
                        baked_bone_ids: Vec::new(),
                    },
                );
            }
            world.resource_mut::<TimelineState>().current_clip_id = Some(second_baked_clip_id);

            discard_spring_bake(&mut world, first_model);

            assert!(!world.has_component::<SpringBake>(first_model));
            assert_eq!(
                first_scheduled_clip(&world, first_model),
                Some(original_clip_id)
            );
            assert!(world.has_component::<SpringBake>(second_model));
            assert_eq!(
                first_scheduled_clip(&world, second_model),
                Some(second_baked_clip_id)
            );
            assert_eq!(
                world.resource::<TimelineState>().current_clip_id,
                Some(second_baked_clip_id)
            );
        }

        #[test]
        fn the_schedule_without_an_untouched_bake_plays_the_clip_it_was_made_from() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let (baked_model, baked_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);
            let source_clip_id = find_clip_named(&world, "take");

            let surviving_schedule = schedule_without_untouched_bake(&world, baked_model);
            world.resource_mut::<ClipLibrary>().get_mut(baked_clip_id);
            let schedule_of_edited_bake = schedule_without_untouched_bake(&world, baked_model);

            assert_eq!(
                surviving_schedule.map(|schedule| schedule.instances[0].source_id),
                source_clip_id
            );
            assert!(schedule_of_edited_bake.is_none());
            assert_eq!(
                first_scheduled_clip(&world, baked_model),
                Some(baked_clip_id)
            );
        }

        #[test]
        fn a_bake_follows_its_source_clip_through_a_reload() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let (baked_model, baked_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);

            reload_clips(&mut world, &mut assets, baked_model, "take");
            let reloaded_clip_id = find_clip_named(&world, "take");
            let source_after_reload = bake_source(&world, baked_model);
            discard_spring_bake(&mut world, baked_model);

            assert!(reloaded_clip_id.is_some());
            assert_eq!(
                source_after_reload,
                reloaded_clip_id.map(SpringBakeSource::Clip)
            );
            assert_eq!(first_scheduled_clip(&world, baked_model), reloaded_clip_id);
            assert_eq!(
                world.resource::<TimelineState>().current_clip_id,
                reloaded_clip_id
            );
            assert!(world.resource::<ClipLibrary>().get(baked_clip_id).is_none());
        }

        #[test]
        fn a_bake_of_a_later_clip_of_a_name_follows_that_clip_through_a_reload() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let first_take_id = register_clip(&world, &mut assets, "take");
            let second_take_id = register_clip(&world, &mut assets, "take");
            let baked_clip_id = register_clip(&world, &mut assets, "take_spring_baked");
            let baked_model = spawn_model_playing(&mut world, baked_clip_id);
            {
                let mut library = world.resource_mut::<ClipLibrary>();
                library.adopt_clip_of_model(first_take_id, baked_model);
                library.adopt_clip_of_model(second_take_id, baked_model);
                library.adopt_bake_clip(baked_clip_id);
            }
            world.insert_component(
                baked_model,
                SpringBake {
                    baked_clip_id,
                    source: SpringBakeSource::Clip(second_take_id),
                    baked_bone_ids: Vec::new(),
                },
            );

            release_spring_bake_source(&mut world, baked_model);
            world
                .resource_mut::<ClipLibrary>()
                .release_model_clips(baked_model);
            let reloaded_first_take_id = register_clip(&world, &mut assets, "take");
            let reloaded_second_take_id = register_clip(&world, &mut assets, "take");
            {
                let mut library = world.resource_mut::<ClipLibrary>();
                library.adopt_clip_of_model(reloaded_first_take_id, baked_model);
                library.adopt_clip_of_model(reloaded_second_take_id, baked_model);
            }
            rebind_spring_bake_source(&mut world, baked_model);

            assert_eq!(
                bake_source(&world, baked_model),
                Some(SpringBakeSource::Clip(reloaded_second_take_id))
            );
        }

        #[test]
        fn a_bake_ends_when_the_reload_does_not_bring_its_source_clip_back() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let (baked_model, baked_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);

            reload_clips(&mut world, &mut assets, baked_model, "renamed take");

            assert!(!world.has_component::<SpringBake>(baked_model));
            assert_eq!(first_scheduled_clip(&world, baked_model), None);
            assert_eq!(world.resource::<TimelineState>().current_clip_id, None);
            assert!(world.resource::<ClipLibrary>().get(baked_clip_id).is_none());
        }

        #[test]
        fn a_bake_of_a_user_clip_keeps_its_source_through_a_reload() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let user_clip_id = register_clip(&world, &mut assets, "user");
            let baked_clip_id = register_clip(&world, &mut assets, "user_spring_baked");
            let baked_model = spawn_model_playing(&mut world, baked_clip_id);
            world.insert_component(
                baked_model,
                SpringBake {
                    baked_clip_id,
                    source: SpringBakeSource::Clip(user_clip_id),
                    baked_bone_ids: Vec::new(),
                },
            );

            reload_clips(&mut world, &mut assets, baked_model, "take");

            assert_eq!(
                bake_source(&world, baked_model),
                Some(SpringBakeSource::Clip(user_clip_id))
            );
        }

        #[test]
        fn a_leaving_model_takes_its_untouched_bake_clip_and_leaves_an_edited_one() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let (untouched_model, untouched_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);
            let (edited_model, edited_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);
            world
                .resource_mut::<ClipLibrary>()
                .get_mut(edited_clip_id)
                .expect("baked clip")
                .duration = 2.0;

            let released_of_untouched = release_untouched_spring_bake(&mut world, untouched_model);
            let released_of_edited = release_untouched_spring_bake(&mut world, edited_model);

            assert_eq!(released_of_untouched, Some(untouched_clip_id));
            assert_eq!(released_of_edited, None);
            let library = world.resource::<ClipLibrary>();
            assert!(library.get(untouched_clip_id).is_none());
            assert!(library.get(edited_clip_id).is_some());
        }

        #[test]
        fn a_removed_model_keeps_the_bake_of_an_edited_clip_under_the_name_of_its_source() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let (untouched_model, _) = spawn_model_with_baked_model_clip(&mut world, &mut assets);
            let (edited_model, edited_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);
            world
                .resource_mut::<ClipLibrary>()
                .get_mut(edited_clip_id)
                .expect("baked clip");

            let kept_of_untouched = keep_edited_spring_bake(&world, untouched_model);
            let kept_of_edited = keep_edited_spring_bake(&world, edited_model).expect("kept bake");
            world.remove_component::<SpringBake>(edited_model);
            kept_of_edited.as_ref().restore(&mut world, edited_model);

            assert!(kept_of_untouched.is_none());
            assert_eq!(
                bake_source(&world, edited_model),
                Some(SpringBakeSource::ReleasedModelClip {
                    clip_name: "take".to_string(),
                    same_name_position: 0,
                })
            );
        }

        #[test]
        fn a_loaded_model_forgets_the_bake_of_a_clip_that_left_the_library() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let (kept_model, _) = spawn_model_with_baked_model_clip(&mut world, &mut assets);
            let (model_without_clip, missing_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);
            world.resource_mut::<ClipLibrary>().remove(missing_clip_id);

            forget_bake_of_missing_clip(&mut world, kept_model);
            forget_bake_of_missing_clip(&mut world, model_without_clip);

            assert!(world.has_component::<SpringBake>(kept_model));
            assert!(!world.has_component::<SpringBake>(model_without_clip));
        }

        #[test]
        fn a_clip_belongs_to_the_model_that_brought_or_baked_it() {
            let mut world = world_with_bake_resources();
            let mut assets = AssetStorage::default();
            let (baked_model, baked_clip_id) =
                spawn_model_with_baked_model_clip(&mut world, &mut assets);
            let brought_clip_id = find_clip_named(&world, "take");
            let user_clip_id = register_clip(&world, &mut assets, "user");

            assert_eq!(find_clip_model(&world, baked_clip_id), Some(baked_model));
            assert_eq!(
                brought_clip_id.and_then(|clip_id| find_clip_model(&world, clip_id)),
                Some(baked_model)
            );
            assert_eq!(find_clip_model(&world, user_clip_id), None);
        }
    }
}
