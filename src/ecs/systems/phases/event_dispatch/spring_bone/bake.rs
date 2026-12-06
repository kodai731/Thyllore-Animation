use super::event::SpringBoneEvent;
use crate::asset::AssetStorage;
use crate::ecs::component::{ClipSchedule, SpringBake, SpringBakeEdit};
use crate::ecs::resource::{ClipLibrary, SpringBoneState, TimelineState};
use crate::ecs::systems::find_active_skeleton;
use crate::ecs::systems::model_load_systems::find_active_model_with;
use crate::ecs::systems::spring_bone_systems::spring_space_for_entity;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::spring_bone::SpringSpace;

pub(super) fn dispatch_spring_bone_bake_events(
    events: &[SpringBoneEvent],
    world: &mut World,
    assets: &mut AssetStorage,
) {
    for event in events {
        match event {
            SpringBoneEvent::Bake => {
                handle_spring_bone_bake(world, assets);
            }
            SpringBoneEvent::DiscardBake => {
                discard_active_spring_bake(world);
            }
            SpringBoneEvent::Rebake => {
                discard_active_spring_bake(world);
                handle_spring_bone_bake(world, assets);
            }
            _ => {}
        }
    }
}

/// An edit of the clip a bake produced marks that bake as edited.
pub fn mark_edited_spring_bake(world: &mut World) {
    let Some(edited_clip_id) = world
        .get_resource::<TimelineState>()
        .and_then(|timeline| timeline.current_clip_id)
    else {
        return;
    };

    for (model_entity, bake) in world.iter_components_mut::<SpringBake>() {
        if bake.baked_clip_id == edited_clip_id && bake.edit == SpringBakeEdit::Untouched {
            bake.edit = SpringBakeEdit::Edited;
            log!(
                "Spring bake of model {:?} marked as edited (manual edit detected)",
                model_entity
            );
        }
    }
}

pub(super) struct SpringBakeInputs {
    pub(super) entity: Entity,
    pub(super) space: SpringSpace,
    pub(super) skeleton: thyllore_anim_core::Skeleton,
    pub(super) setup: crate::ecs::component::SpringBoneSetup,
    pub(super) constraints: Option<crate::ecs::component::ConstraintSet>,
    pub(super) source_id: SourceClipId,
    pub(super) looping: bool,
    pub(super) anim_clip: thyllore_anim_core::AnimationClip,
    pub(super) source_editable: thyllore_anim_core::editable::EditableAnimationClip,
}

pub(super) fn find_spring_bake_inputs(
    world: &World,
    assets: &AssetStorage,
) -> Option<SpringBakeInputs> {
    use crate::ecs::component::{ConstraintSet, SpringBoneSetup, WithSpringBone};
    use crate::ecs::resource::BakedHumanoidClips;

    let skeleton = match find_active_skeleton(world, assets) {
        Some(skeleton) => skeleton.clone(),
        None => {
            msg_warn!("Spring bone bake failed: no skeleton found");
            return None;
        }
    };

    let spring_entity = find_active_model_with::<WithSpringBone>(world);

    let Some(entity) = spring_entity else {
        msg_warn!("Spring bone bake failed: no WithSpringBone entity");
        return None;
    };

    let setup = match world.get_component::<SpringBoneSetup>(entity) {
        Some(s) => s.clone(),
        None => {
            msg_warn!("Spring bone bake failed: no SpringBoneSetup");
            return None;
        }
    };

    let constraints = world.get_component::<ConstraintSet>(entity).cloned();

    let timeline_state = world.resource::<TimelineState>();
    let source_id = timeline_state.current_clip_id;
    let looping = timeline_state.looping;
    drop(timeline_state);

    let clip_library = world.resource::<ClipLibrary>();
    let source_editable = match source_id.and_then(|id| clip_library.get(id)) {
        Some(editable) => editable.clone(),
        None => {
            drop(clip_library);
            msg_warn!("Spring bone bake failed: no current clip");
            return None;
        }
    };

    let baked = match world.get_resource::<BakedHumanoidClips>() {
        Some(b) => b,
        None => {
            drop(clip_library);
            msg_warn!("Spring bone bake failed: no BakedHumanoidClips resource");
            return None;
        }
    };

    let source_id = match source_id {
        Some(id) => id,
        None => {
            drop(clip_library);
            msg_warn!("Spring bone bake failed: no current clip id");
            return None;
        }
    };

    let asset_id = match crate::ecs::systems::animation::collect::resolve_playable_asset(
        source_id,
        entity,
        &clip_library,
        &baked,
    ) {
        Some(id) => id,
        None => {
            drop(clip_library);
            msg_warn!("Spring bone bake failed: no playable asset for source");
            return None;
        }
    };
    drop(clip_library);

    let anim_clip = match assets.animation_clips.get(&asset_id) {
        Some(entry) => entry.clip.clone(),
        None => {
            msg_warn!("Spring bone bake failed: animation clip asset not found");
            return None;
        }
    };

    Some(SpringBakeInputs {
        entity,
        space: spring_space_for_entity(world, entity),
        skeleton,
        setup,
        constraints,
        source_id,
        looping,
        anim_clip,
        source_editable,
    })
}

fn handle_spring_bone_bake(world: &mut World, assets: &mut AssetStorage) {
    use crate::ecs::systems::spring_bone_bake_systems::{
        merge_bake_into_clip, spring_bone_bake, BakeConfig,
    };

    let inputs = match find_spring_bake_inputs(world, assets) {
        Some(i) => i,
        None => return,
    };
    if world.has_component::<SpringBake>(inputs.entity) {
        msg_warn!("Spring bone bake failed: the model is already baked");
        return;
    }

    let config = BakeConfig {
        start_time: 0.0,
        end_time: inputs.anim_clip.duration,
        sample_rate: 30.0,
        space: inputs.space,
    };

    let bake_result = spring_bone_bake(
        &config,
        &inputs.setup,
        &inputs.skeleton,
        &inputs.anim_clip,
        inputs.constraints.as_ref(),
        inputs.looping,
    );

    let mut merged = inputs.source_editable;
    merge_bake_into_clip(&mut merged, &bake_result, &inputs.skeleton);
    merged.name = format!("{}_spring_baked", merged.name);

    log!(
        "[BakeDebug] bake_result: baked_bone_ids={:?}, clip_tracks={}",
        bake_result.baked_bone_ids,
        bake_result.clip.tracks.len()
    );
    log!(
        "[BakeDebug] merged clip: name={}, tracks={}, duration={}",
        merged.name,
        merged.tracks.len(),
        merged.duration
    );

    let baked_clip_id = crate::ecs::systems::clip_library_register_and_activate(
        &mut world.resource_mut::<ClipLibrary>(),
        assets,
        merged,
    );
    let is_scheduled =
        replace_first_scheduled_clip(world, inputs.entity, inputs.source_id, baked_clip_id);
    log!(
        "[BakeDebug] model {:?}: schedule plays the baked clip={}",
        inputs.entity,
        is_scheduled
    );

    world.insert_component(
        inputs.entity,
        SpringBake {
            baked_clip_id,
            original_clip_id: inputs.source_id,
            baked_bone_ids: bake_result.baked_bone_ids,
            edit: SpringBakeEdit::Untouched,
        },
    );
    world.resource_mut::<TimelineState>().current_clip_id = Some(baked_clip_id);

    log!("Spring bone baked to new clip (id={})", baked_clip_id);
}

/// Swaps the clip the model's first instance plays; other models that play `from` keep it.
fn replace_first_scheduled_clip(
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

fn discard_active_spring_bake(world: &mut World) {
    match find_active_model_with::<SpringBake>(world) {
        Some(model_entity) => discard_spring_bake(world, model_entity),
        None => msg_warn!("Discard spring bone bake: the active model has no bake"),
    }
}

/// Takes the model back to its original clip and to the realtime simulation.
pub fn discard_spring_bake(world: &mut World, model_entity: Entity) {
    let Some(bake) = world.get_component::<SpringBake>(model_entity).cloned() else {
        return;
    };
    world.remove_component::<SpringBake>(model_entity);

    if let Some(mut spring_state) = world.get_resource_mut::<SpringBoneState>() {
        spring_state.simulations.remove(&model_entity);
    }
    replace_first_scheduled_clip(
        world,
        model_entity,
        bake.baked_clip_id,
        bake.original_clip_id,
    );
    world
        .resource_mut::<ClipLibrary>()
        .remove(bake.baked_clip_id);

    let mut timeline_state = world.resource_mut::<TimelineState>();
    if timeline_state.current_clip_id == Some(bake.baked_clip_id) {
        timeline_state.current_clip_id = Some(bake.original_clip_id);
    }

    log!(
        "Discarded spring bone bake of model {:?}, restored original clip",
        model_entity
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::systems::{clip_library_register_and_activate, clip_schedule_add_instance};
    use thyllore_anim_core::editable::EditableAnimationClip;

    fn register_clip(world: &World, assets: &mut AssetStorage, name: &str) -> SourceClipId {
        let clip = EditableAnimationClip::new(0, name.to_string());
        clip_library_register_and_activate(&mut world.resource_mut::<ClipLibrary>(), assets, clip)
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

    #[test]
    fn a_bake_swaps_the_clip_of_its_model_only() {
        let mut world = world_with_bake_resources();
        let mut assets = AssetStorage::default();
        let shared_clip_id = register_clip(&world, &mut assets, "shared");
        let baked_clip_id = register_clip(&world, &mut assets, "shared_spring_baked");
        let baked_model = spawn_model_playing(&mut world, shared_clip_id);
        let other_model = spawn_model_playing(&mut world, shared_clip_id);

        let is_scheduled =
            replace_first_scheduled_clip(&mut world, baked_model, shared_clip_id, baked_clip_id);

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
                    original_clip_id,
                    baked_bone_ids: Vec::new(),
                    edit: SpringBakeEdit::Untouched,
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
    fn editing_a_baked_clip_marks_the_bake_that_produced_it() {
        let mut world = world_with_bake_resources();
        let mut assets = AssetStorage::default();
        let original_clip_id = register_clip(&world, &mut assets, "take");
        let baked_clip_id = register_clip(&world, &mut assets, "take_spring_baked");
        let baked_model = spawn_model_playing(&mut world, baked_clip_id);
        world.insert_component(
            baked_model,
            SpringBake {
                baked_clip_id,
                original_clip_id,
                baked_bone_ids: Vec::new(),
                edit: SpringBakeEdit::Untouched,
            },
        );

        world.resource_mut::<TimelineState>().current_clip_id = Some(original_clip_id);
        mark_edited_spring_bake(&mut world);
        let edit_after_other_clip = world
            .get_component::<SpringBake>(baked_model)
            .map(|b| b.edit);

        world.resource_mut::<TimelineState>().current_clip_id = Some(baked_clip_id);
        mark_edited_spring_bake(&mut world);
        let edit_after_baked_clip = world
            .get_component::<SpringBake>(baked_model)
            .map(|b| b.edit);

        assert_eq!(edit_after_other_clip, Some(SpringBakeEdit::Untouched));
        assert_eq!(edit_after_baked_clip, Some(SpringBakeEdit::Edited));
    }
}
