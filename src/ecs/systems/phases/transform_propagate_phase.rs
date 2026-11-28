use std::collections::HashMap;
use std::time::Instant;

use crate::ecs::resource::BoneGizmoData;
use crate::ecs::resource::{AnimationType, PhaseSubTimings};
use crate::ecs::systems::skeleton_gizmos_clear;
use crate::ecs::systems::transform_propagation_system;
use crate::ecs::FrameContext;
use thyllore_anim_core::SkeletonId;

pub const TRANSFORM_PROPAGATE_PHASE: &str = "transform_propagate";

pub fn run_transform_propagate_phase(
    ctx: &mut FrameContext,
    displayed_skeleton: Option<(SkeletonId, AnimationType)>,
) {
    let mut sub: HashMap<String, f32> = HashMap::new();

    let t = Instant::now();
    transform_propagation_system(ctx.world);
    sub.insert(
        "transform_propagation_system".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    sync_displayed_skeleton(ctx.world, displayed_skeleton);
    sub.insert(
        "bone_gizmo_cache".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    ctx.world
        .resource_mut::<PhaseSubTimings>()
        .phases
        .insert(TRANSFORM_PROPAGATE_PHASE, sub);
}

fn sync_displayed_skeleton(
    world: &mut crate::ecs::world::World,
    displayed_skeleton: Option<(SkeletonId, AnimationType)>,
) {
    if !world.contains_resource::<BoneGizmoData>() {
        return;
    }

    match displayed_skeleton {
        Some((skeleton_id, animation_type)) => {
            let mut bone_gizmo = world.resource_mut::<BoneGizmoData>();
            bone_gizmo.cached_skeleton_id = Some(skeleton_id);
            bone_gizmo.cached_animation_type = animation_type;
        }
        None if skeleton_gizmos_are_stale(world) => skeleton_gizmos_clear(world),
        None => {}
    }
}

fn skeleton_gizmos_are_stale(world: &crate::ecs::world::World) -> bool {
    use crate::ecs::world::Animator;

    let has_cached_skeleton = world
        .resource::<BoneGizmoData>()
        .cached_skeleton_id
        .is_some();
    let has_animated_entity = world.iter_components::<Animator>().next().is_some();
    has_cached_skeleton && !has_animated_entity
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::{motion_path_position, MotionPath};
    use crate::ecs::resource::FrameClock;
    use crate::ecs::systems::sync_motion_paths;
    use crate::ecs::world::{Animator, GlobalTransform, Transform};
    use glam::{Mat4, Vec3};

    fn create_world_with_animated_entity(translation: Vec3) -> crate::ecs::world::World {
        let mut world = crate::ecs::world::World::new();

        let mut transform = Transform::default();
        transform.translation = translation;
        let global_matrix = Mat4::from_translation(translation);

        let parent = world
            .entity()
            .with_name("test_model")
            .with_transform(transform)
            .with_visible(true)
            .with_animator(Animator::new())
            .build();
        world.insert_component(parent, GlobalTransform(global_matrix));

        world
            .entity()
            .with_name("test_mesh")
            .with_global_transform()
            .with_visible(true)
            .with_parent(parent)
            .with_mesh(1, 0)
            .build();

        world
    }

    fn insert_bone_gizmo_with_cached_skeleton(world: &mut crate::ecs::world::World) {
        let mut bone_gizmo = BoneGizmoData::default();
        bone_gizmo.visible = true;
        bone_gizmo.cached_skeleton_id = Some(1);
        world.insert_resource(bone_gizmo);
    }

    #[test]
    fn skeleton_gizmos_stay_while_animated_entity_exists() {
        let mut world = create_world_with_animated_entity(Vec3::new(0.0, 0.0, 0.0));
        insert_bone_gizmo_with_cached_skeleton(&mut world);

        assert!(!skeleton_gizmos_are_stale(&world));
    }

    #[test]
    fn skeleton_gizmos_clear_after_animated_entity_is_despawned() {
        let mut world = create_world_with_animated_entity(Vec3::new(0.0, 0.0, 0.0));
        insert_bone_gizmo_with_cached_skeleton(&mut world);
        let animated: Vec<u64> = world
            .iter_components::<Animator>()
            .map(|(entity, _)| entity)
            .collect();
        for entity in animated {
            world.despawn(entity);
        }

        assert!(skeleton_gizmos_are_stale(&world));
        skeleton_gizmos_clear(&mut world);

        let bone_gizmo = world.resource::<BoneGizmoData>();
        assert!(!bone_gizmo.visible);
        assert!(bone_gizmo.cached_skeleton_id.is_none());
    }

    #[test]
    fn motion_path_position_reaches_global_transform_in_the_same_frame() {
        let mut world = crate::ecs::world::World::new();
        world.insert_resource(FrameClock::fixed(FrameClock::BATCH_DELTA_SECONDS));
        world.resource_mut::<FrameClock>().frame = 15;

        let path = MotionPath {
            center: Vec3::new(1.0, 2.0, 3.0),
            radius: 5.0,
            angular_speed: 1.0,
            phase_offset: 0.0,
            enabled: true,
        };
        let entity = world.spawn();
        world.insert_component(entity, path.clone());
        world.insert_component(entity, GlobalTransform(Mat4::IDENTITY));

        sync_motion_paths(&mut world);
        transform_propagation_system(&mut world);

        let frame_time = world.resource::<FrameClock>().fixed_time_seconds().unwrap();
        let expected_position = motion_path_position(&path, frame_time);
        let global = world.get_component::<GlobalTransform>(entity).unwrap().0;
        assert_eq!(global.w_axis.truncate(), expected_position);
    }
}
