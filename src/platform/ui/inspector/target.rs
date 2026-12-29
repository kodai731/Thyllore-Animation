use crate::ecs::resource::EntitySelection;
use crate::ecs::systems::displayed_bone_id;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::BoneId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InspectorTarget {
    Entity(Entity),
    Bone(BoneId),
}

pub(super) fn inspector_target(world: &World, state: &EntitySelection) -> Option<InspectorTarget> {
    let selected_entity = state.selected_entity?;

    Some(match displayed_bone_id(world, selected_entity) {
        Some(bone_id) => InspectorTarget::Bone(bone_id),
        None => InspectorTarget::Entity(selected_entity),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::BoneEntity;
    use crate::ecs::resource::BoneGizmoData;
    use crate::ecs::systems::hierarchy_select;

    fn world_displaying_skeleton(skeleton_id: u32) -> World {
        let mut world = World::new();
        let mut bone_gizmo = BoneGizmoData::default();
        bone_gizmo.cached_skeleton_id = Some(skeleton_id);
        world.insert_resource(bone_gizmo);
        world
    }

    fn selecting(entity: Entity) -> EntitySelection {
        let mut state = EntitySelection::default();
        hierarchy_select(&mut state, entity);
        state
    }

    #[test]
    fn a_selected_bone_entity_targets_the_bone() {
        let mut world = world_displaying_skeleton(1);
        let bone_entity = world.spawn();
        world.insert_component(
            bone_entity,
            BoneEntity {
                skeleton_id: 1,
                bone_id: 4,
            },
        );

        assert_eq!(
            inspector_target(&world, &selecting(bone_entity)),
            Some(InspectorTarget::Bone(4))
        );
    }

    #[test]
    fn any_other_selected_entity_targets_the_entity() {
        let mut world = world_displaying_skeleton(1);
        let entity = world.spawn();

        assert_eq!(
            inspector_target(&world, &selecting(entity)),
            Some(InspectorTarget::Entity(entity))
        );
    }

    #[test]
    fn nothing_selected_targets_nothing() {
        let world = world_displaying_skeleton(1);

        assert_eq!(inspector_target(&world, &EntitySelection::default()), None);
    }
}
