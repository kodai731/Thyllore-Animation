use super::event::SpringBoneEvent;
use crate::asset::AssetStorage;
use crate::ecs::component::{SpringBake, SpringBakeSource};
use crate::ecs::resource::{ClipLibrary, TimelineState};
use crate::ecs::systems::model_load_systems::find_active_model_with;
use crate::ecs::systems::spring_bone_bake_systems::discard_spring_bake;
use crate::ecs::systems::spring_bone_systems::spring_space_for_entity;
use crate::ecs::systems::{find_active_skeleton, hold_shown_clip_across};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_anim_core::spring_bone::SpringSpace;
use thyllore_history_core::EditLabel;

pub(super) fn dispatch_spring_bone_bake_events(
    events: &[SpringBoneEvent],
    world: &mut World,
    assets: &mut AssetStorage,
) {
    for event in events {
        match event {
            SpringBoneEvent::Bake => hold_shown_clip_across(world, event.edit_label(), |world| {
                handle_spring_bone_bake(world, assets)
            }),
            SpringBoneEvent::DiscardBake => {
                hold_shown_clip_across(world, event.edit_label(), discard_active_spring_bake)
            }
            SpringBoneEvent::Rebake => hold_shown_clip_across(world, event.edit_label(), |world| {
                discard_active_spring_bake(world);
                handle_spring_bone_bake(world, assets);
            }),
            _ => {}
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
        merge_bake_into_clip, replace_first_scheduled_clip, spring_bone_bake, BakeConfig,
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

    let baked_clip_id = {
        let mut clip_library = world.resource_mut::<ClipLibrary>();
        let baked_clip_id = crate::ecs::systems::clip_library_register_and_activate(
            &mut clip_library,
            assets,
            merged,
        );
        clip_library.adopt_bake_clip(baked_clip_id);
        baked_clip_id
    };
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
            source: SpringBakeSource::Clip(inputs.source_id),
            baked_bone_ids: bake_result.baked_bone_ids,
        },
    );
    world.resource_mut::<TimelineState>().current_clip_id = Some(baked_clip_id);

    log!("Spring bone baked to new clip (id={})", baked_clip_id);
}

fn discard_active_spring_bake(world: &mut World) {
    match find_active_model_with::<SpringBake>(world) {
        Some(model_entity) => discard_spring_bake(world, model_entity),
        None => msg_warn!("Discard spring bone bake: the active model has no bake"),
    }
}
