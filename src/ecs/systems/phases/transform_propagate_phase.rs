use std::collections::HashMap;
use std::time::Instant;

use crate::ecs::component::ImportedModel;
use crate::ecs::resource::BoneGizmoData;
use crate::ecs::resource::PhaseSubTimings;
use crate::ecs::systems::model_bone_gizmo_scale;
use crate::ecs::systems::model_load_systems::find_active_model_entity;
use crate::ecs::systems::skeleton_gizmos_clear;
use crate::ecs::systems::transform_propagation_system;
use crate::ecs::FrameContext;

pub const TRANSFORM_PROPAGATE_PHASE: &str = "transform_propagate";

pub fn run_transform_propagate_phase(ctx: &mut FrameContext) {
    let mut sub: HashMap<String, f32> = HashMap::new();

    let t = Instant::now();
    transform_propagation_system(ctx.world);
    sub.insert(
        "transform_propagation_system".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    let t = Instant::now();
    sync_displayed_skeleton(ctx.world);
    sub.insert(
        "bone_gizmo_cache".to_string(),
        t.elapsed().as_secs_f32() * 1000.0,
    );

    ctx.world
        .resource_mut::<PhaseSubTimings>()
        .phases
        .insert(TRANSFORM_PROPAGATE_PHASE, sub);
}

/// The bone gizmo shows the first skeleton of the model the editor works on, at that model's scale.
fn sync_displayed_skeleton(world: &mut crate::ecs::world::World) {
    if !world.contains_resource::<BoneGizmoData>() {
        return;
    }
    let active_skeleton = find_active_model_entity(world).and_then(|model_entity| {
        let imported = world.get_component::<ImportedModel>(model_entity)?;
        let skeleton_id = imported.skeleton_ids.first().copied()?;
        Some((skeleton_id, model_bone_gizmo_scale(world, model_entity)))
    });
    let displayed_skeleton = world.resource::<BoneGizmoData>().cached_skeleton_id;

    match (active_skeleton, displayed_skeleton) {
        (Some((skeleton_id, mesh_scale)), _) => {
            let mut bone_gizmo = world.resource_mut::<BoneGizmoData>();
            bone_gizmo.cached_skeleton_id = Some(skeleton_id);
            bone_gizmo.mesh_scale = mesh_scale;
        }
        (None, Some(_)) => skeleton_gizmos_clear(world),
        (None, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::{motion_path_position, MotionPath};
    use crate::ecs::resource::{EntitySelection, FrameClock};
    use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;
    use crate::ecs::systems::sync_motion_paths;
    use crate::ecs::world::GlobalTransform;
    use glam::{Mat4, Vec3};
    use thyllore_anim_core::SkeletonId;

    fn world_showing_skeleton(skeleton_id: SkeletonId) -> crate::ecs::world::World {
        let mut world = crate::ecs::world::World::new();
        let mut bone_gizmo = BoneGizmoData::default();
        bone_gizmo.visible = true;
        bone_gizmo.cached_skeleton_id = Some(skeleton_id);
        world.insert_resource(bone_gizmo);
        world
    }

    fn spawn_model_with_skeleton(
        world: &mut crate::ecs::world::World,
        skeleton_id: SkeletonId,
    ) -> crate::ecs::world::Entity {
        let model_entity = spawn_loaded_model_for_test(world, "model.fbx");
        world.insert_component(
            model_entity,
            ImportedModel {
                skeleton_ids: vec![skeleton_id],
                ..ImportedModel::default()
            },
        );
        model_entity
    }

    #[test]
    fn bone_gizmo_shows_the_skeleton_of_the_only_model() {
        let mut world = world_showing_skeleton(1);
        spawn_model_with_skeleton(&mut world, 4);

        sync_displayed_skeleton(&mut world);

        assert_eq!(
            world.resource::<BoneGizmoData>().cached_skeleton_id,
            Some(4)
        );
    }

    #[test]
    fn bone_gizmo_follows_the_selection_between_two_models() {
        let mut world = world_showing_skeleton(1);
        spawn_model_with_skeleton(&mut world, 4);
        let selected_model = spawn_model_with_skeleton(&mut world, 7);
        let mut hierarchy = EntitySelection::default();
        hierarchy.selected_entity = Some(selected_model);
        world.insert_resource(hierarchy);

        sync_displayed_skeleton(&mut world);

        assert_eq!(
            world.resource::<BoneGizmoData>().cached_skeleton_id,
            Some(7)
        );
    }

    #[test]
    fn bone_gizmo_takes_the_scale_of_the_selected_model() {
        use crate::ecs::component::AnimationMeta;
        use thyllore_anim_core::AnimationType;

        let mut world = world_showing_skeleton(1);
        spawn_model_with_skeleton(&mut world, 4);
        let node_animated_model = spawn_model_with_skeleton(&mut world, 7);
        world.insert_component(
            node_animated_model,
            AnimationMeta {
                animation_type: AnimationType::Node,
                node_animation_scale: 0.01,
            },
        );
        let mut hierarchy = EntitySelection::default();
        hierarchy.selected_entity = Some(node_animated_model);
        world.insert_resource(hierarchy);

        sync_displayed_skeleton(&mut world);

        assert_eq!(world.resource::<BoneGizmoData>().mesh_scale, 0.01);
    }

    #[test]
    fn bone_gizmo_clears_when_no_model_is_the_one_being_edited() {
        let mut world = world_showing_skeleton(1);
        spawn_model_with_skeleton(&mut world, 4);
        spawn_model_with_skeleton(&mut world, 7);

        sync_displayed_skeleton(&mut world);

        let bone_gizmo = world.resource::<BoneGizmoData>();
        assert!(!bone_gizmo.shows_skeleton());
        assert!(bone_gizmo.cached_skeleton_id.is_none());
    }

    #[test]
    fn hidden_bone_gizmo_stays_hidden_when_a_model_becomes_the_one_being_edited() {
        let mut world = world_showing_skeleton(1);
        world.resource_mut::<BoneGizmoData>().visible = false;
        spawn_model_with_skeleton(&mut world, 4);
        let selected_model = spawn_model_with_skeleton(&mut world, 7);
        world.insert_resource(EntitySelection::default());

        sync_displayed_skeleton(&mut world);
        world.resource_mut::<EntitySelection>().selected_entity = Some(selected_model);
        sync_displayed_skeleton(&mut world);

        let bone_gizmo = world.resource::<BoneGizmoData>();
        assert_eq!(bone_gizmo.cached_skeleton_id, Some(7));
        assert!(!bone_gizmo.visible);
    }

    #[test]
    fn shown_bone_gizmo_comes_back_with_the_model_being_edited() {
        let mut world = world_showing_skeleton(1);
        spawn_model_with_skeleton(&mut world, 4);
        let selected_model = spawn_model_with_skeleton(&mut world, 7);
        world.insert_resource(EntitySelection::default());

        sync_displayed_skeleton(&mut world);
        world.resource_mut::<EntitySelection>().selected_entity = Some(selected_model);
        sync_displayed_skeleton(&mut world);

        assert!(world.resource::<BoneGizmoData>().shows_skeleton());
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
