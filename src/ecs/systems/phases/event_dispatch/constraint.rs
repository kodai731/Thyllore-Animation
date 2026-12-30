use crate::asset::AssetStorage;
use crate::ecs::component::SpringBake;
use crate::ecs::events::UiCommand;
use crate::ecs::systems::spring_bone_bake_systems::discard_spring_bake;
use crate::ecs::systems::{find_model_skeleton, hold_shown_clip_across};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::{BoneId, ConstraintId, ConstraintType};
use thyllore_history_core::EditLabel;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum ConstraintEvent {
    CreateTestConstraints,
    ClearTestConstraints,
    AddTestSpringBones,
    ClearSpringBones,
    #[edit_label("Add constraint")]
    Add {
        entity: Entity,
        constraint_type_index: u8,
        constrained_bone: Option<BoneId>,
    },
    #[edit_label("Remove constraint")]
    Remove {
        entity: Entity,
        constraint_id: ConstraintId,
    },
    #[edit_label("Edit constraint")]
    Update {
        entity: Entity,
        constraint_id: ConstraintId,
        constraint: ConstraintType,
    },
    #[edit_label("Bake constraints to keyframes")]
    BakeToKeyframes {
        entity: Entity,
        sample_fps: f32,
    },
}

impl UiCommand for ConstraintEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        let events = [*self];
        dispatch_debug_constraint_events(&events, world, assets);
        dispatch_constraint_edit_events(&events, world);
        dispatch_constraint_bake_events(&events, world, assets);
    }
}

fn dispatch_debug_constraint_events(
    events: &[ConstraintEvent],
    world: &mut World,
    assets: &mut AssetStorage,
) {
    use crate::ecs::systems::debug_constraint_systems::{
        clear_test_constraints, create_test_constraints,
    };
    use crate::ecs::systems::debug_spring_bone_systems::{
        clear_spring_bones, create_test_spring_bones,
    };

    for event in events {
        match event {
            ConstraintEvent::CreateTestConstraints => {
                create_test_constraints(world, assets);
            }
            ConstraintEvent::ClearTestConstraints => {
                clear_test_constraints(world);
            }
            ConstraintEvent::AddTestSpringBones => {
                create_test_spring_bones(world, assets);
            }
            ConstraintEvent::ClearSpringBones => {
                hold_shown_clip_across(world, event.edit_label(), |world| {
                    for baked_model in world.component_entities::<SpringBake>() {
                        discard_spring_bake(world, baked_model);
                    }
                });
                clear_spring_bones(world);
            }
            _ => {}
        }
    }
}

fn dispatch_constraint_edit_events(events: &[ConstraintEvent], world: &mut World) {
    use crate::ecs::systems::constraint_edit_systems::{
        handle_constraint_add, handle_constraint_remove, handle_constraint_update,
    };

    for event in events {
        match event {
            ConstraintEvent::Add {
                entity,
                constraint_type_index,
                constrained_bone,
            } => {
                handle_constraint_add(world, *entity, *constraint_type_index, *constrained_bone);
            }
            ConstraintEvent::Remove {
                entity,
                constraint_id,
            } => {
                handle_constraint_remove(world, *entity, *constraint_id);
            }
            ConstraintEvent::Update {
                entity,
                constraint_id,
                constraint,
            } => {
                handle_constraint_update(world, *entity, *constraint_id, constraint);
            }
            _ => {}
        }
    }
}

fn dispatch_constraint_bake_events(
    events: &[ConstraintEvent],
    world: &mut World,
    assets: &mut AssetStorage,
) {
    use crate::ecs::component::ConstraintSet;
    use crate::ecs::resource::{ClipLibrary, TimelineState};
    use crate::ecs::systems::constraint_bake_systems::{
        constraint_bake_evaluate, constraint_bake_register, constraint_bake_rest_pose,
    };

    for event in events {
        let ConstraintEvent::BakeToKeyframes { entity, sample_fps } = event else {
            continue;
        };

        let skeleton = match find_model_skeleton(world, assets, *entity) {
            Some(skeleton) => skeleton.clone(),
            None => {
                log_error!("Bake failed: no skeleton found");
                continue;
            }
        };

        let constraint_set = match world.get_component::<ConstraintSet>(*entity) {
            Some(set) => set.clone(),
            None => {
                log_error!("Bake failed: no ConstraintSet on entity");
                continue;
            }
        };

        let timeline_state = world.resource::<TimelineState>();
        let clip_id = timeline_state.current_clip_id;
        let looping = timeline_state.looping;
        drop(timeline_state);

        let mut baked = if let Some(source_id) = clip_id {
            let clip_library = world.resource::<ClipLibrary>();
            match clip_library.get(source_id) {
                Some(editable) => {
                    let anim_clip = thyllore_anim_core::editable::clip_to_animation(editable);
                    let source_name = editable.name.clone();
                    drop(clip_library);

                    let mut result = constraint_bake_evaluate(
                        &anim_clip,
                        &skeleton,
                        &constraint_set,
                        *sample_fps,
                        looping,
                    );
                    result.name = format!("{}_baked", source_name);
                    result
                }
                None => {
                    drop(clip_library);
                    constraint_bake_rest_pose(&skeleton, &constraint_set)
                }
            }
        } else {
            constraint_bake_rest_pose(&skeleton, &constraint_set)
        };

        baked.name = if baked.name.is_empty() {
            "baked".to_string()
        } else {
            baked.name
        };

        let mut clip_library = world.resource_mut::<ClipLibrary>();
        let new_id = constraint_bake_register(&mut clip_library, assets, baked);
        log!("Baked constraints to new clip (id={})", new_id);
    }
}
