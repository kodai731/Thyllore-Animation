use crate::ecs::component::{
    apply_camera_param_value, CameraComponent, CameraParam, CAMERA_DOMAIN,
};
use crate::ecs::resource::ClipLibrary;
use crate::ecs::world::{Entity, Transform, World};
use thyllore_anim_core::editable::{EditableAnimationClip, PropertyType};

/// Writes each camera's sampled scalar curves into its `Transform` and `CameraComponent`.
pub fn sync_camera_curves(world: &mut World) {
    let camera_entities: Vec<Entity> = world
        .iter_components::<CameraComponent>()
        .map(|(e, _)| e)
        .collect();

    if camera_entities.is_empty() {
        return;
    }

    let clips: Vec<(Entity, EditableAnimationClip, f32)> = {
        let clip_library = match world.get_resource::<ClipLibrary>() {
            Some(cl) => cl,
            None => return,
        };
        camera_entities
            .iter()
            .filter_map(|&e| {
                let clip_id = crate::ecs::systems::find_entity_clip_id(world, e)?;
                let clip = clip_library.get(clip_id)?.clone();
                let time = (CAMERA_DOMAIN.local_time)(world, e)?;
                Some((e, clip, time))
            })
            .collect()
    };

    for (entity, clip, time) in clips {
        let values: Vec<(PropertyType, f32)> =
            crate::ecs::systems::sampled_scalar_values(&clip, time);

        let mut transform = match world.get_component::<Transform>(entity) {
            Some(t) => t.clone(),
            None => continue,
        };
        let mut camera = match world.get_component::<CameraComponent>(entity) {
            Some(c) => c.clone(),
            None => continue,
        };

        for (property_type, value) in values {
            if let Some(param) = CameraParam::from_property_type(property_type) {
                apply_camera_param_value(&mut transform, &mut camera, param, value);
            }
        }

        if let Some(t) = world.get_component_mut::<Transform>(entity) {
            *t = transform;
        }
        if let Some(c) = world.get_component_mut::<CameraComponent>(entity) {
            *c = camera;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::resource::TimelineState;

    #[test]
    fn test_sync_camera_curves_translation_x() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState {
            current_time: 0.5,
            ..Default::default()
        });
        let entity = world.spawn();
        world.insert_component(entity, Transform::default());
        world.insert_component(entity, CameraComponent::default());
        world.insert_component(entity, crate::ecs::component::ClipSchedule::default());

        let clip_id = crate::ecs::systems::ensure_entity_clip(
            &mut world,
            &mut assets,
            entity,
            &CAMERA_DOMAIN,
        );

        {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            let mut clip = clip_library.get_mut(clip_id).unwrap();
            crate::ecs::systems::scalar_clip_insert_key(
                &mut clip,
                CameraParam::TranslationX.property_type(),
                0.0,
                0.0,
            );
            crate::ecs::systems::scalar_clip_insert_key(
                &mut clip,
                CameraParam::TranslationX.property_type(),
                1.0,
                10.0,
            );
        }

        sync_camera_curves(&mut world);

        let transform = world.get_component::<Transform>(entity).unwrap();
        let x = transform.translation.x;
        assert!(
            (x - 5.0).abs() < 1e-3,
            "expected translation.x ~= 5.0, got {}",
            x
        );
    }

    #[test]
    fn test_gendop_trajectory_drives_camera() {
        let mut world = World::new();
        let mut assets = AssetStorage::default();
        world.insert_resource(ClipLibrary::default());
        world.insert_resource(TimelineState {
            current_time: 0.0,
            ..Default::default()
        });
        let entity = world.spawn();
        world.insert_component(entity, Transform::default());
        world.insert_component(entity, CameraComponent::default());
        world.insert_component(entity, crate::ecs::component::ClipSchedule::default());

        let clip_id = crate::ecs::systems::ensure_entity_clip(
            &mut world,
            &mut assets,
            entity,
            &CAMERA_DOMAIN,
        );

        {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            let mut clip = clip_library.get_mut(clip_id).unwrap();
            crate::ecs::systems::scalar_clip_insert_key(
                &mut clip,
                CameraParam::TranslationY.property_type(),
                0.0,
                0.0,
            );
            crate::ecs::systems::scalar_clip_insert_key(
                &mut clip,
                CameraParam::TranslationY.property_type(),
                1.0,
                2.5,
            );
        }

        world.resource_mut::<TimelineState>().current_time = 1.0;
        sync_camera_curves(&mut world);
        let transform = world.get_component::<Transform>(entity).unwrap();
        assert!(
            (transform.translation.y - 2.5).abs() < 1e-4,
            "expected translation.y ~= 2.5 at t=1.0, got {}",
            transform.translation.y
        );

        world.resource_mut::<TimelineState>().current_time = 0.5;
        sync_camera_curves(&mut world);
        let transform = world.get_component::<Transform>(entity).unwrap();
        assert!(
            transform.translation.y > 0.0 && transform.translation.y < 2.5,
            "expected translation.y between 0.0 and 2.5 at t=0.5, got {}",
            transform.translation.y
        );
    }
}
