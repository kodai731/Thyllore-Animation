use std::collections::HashSet;

use crate::asset::AssetStorage;
use crate::ecs::component::ClipSchedule;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::EditHistory;
use crate::ecs::systems::ClipScheduleEdit;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{
    BlendMode, ClipGroupId, ClipInstanceId, ClipTrackIndex, Extrapolation, SourceClipId,
};
use thyllore_vulkan_core::resource::GraphicsResources;

use super::apply_clip_instance_events;

#[derive(Clone, Debug)]
pub enum ClipInstanceEvent {
    Select {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    Deselect,
    Move {
        entity: Entity,
        instance_id: ClipInstanceId,
        new_start_time: f32,
        new_track: ClipTrackIndex,
    },
    TrimStart {
        entity: Entity,
        instance_id: ClipInstanceId,
        new_clip_in: f32,
    },
    TrimEnd {
        entity: Entity,
        instance_id: ClipInstanceId,
        new_clip_out: f32,
    },
    ToggleMute {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    Delete {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    SetWeight {
        entity: Entity,
        instance_id: ClipInstanceId,
        weight: f32,
    },
    SetBlendMode {
        entity: Entity,
        instance_id: ClipInstanceId,
        blend_mode: BlendMode,
    },
    SetExtrapolation {
        entity: Entity,
        instance_id: ClipInstanceId,
        extrapolation: Extrapolation,
    },
    Duplicate {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    GroupCreate {
        entity: Entity,
        name: String,
    },
    GroupDelete {
        entity: Entity,
        group_id: ClipGroupId,
    },
    GroupAddInstance {
        entity: Entity,
        group_id: ClipGroupId,
        instance_id: ClipInstanceId,
    },
    GroupRemoveInstance {
        entity: Entity,
        group_id: ClipGroupId,
        instance_id: ClipInstanceId,
    },
    GroupToggleMute {
        entity: Entity,
        group_id: ClipGroupId,
    },
    GroupSetWeight {
        entity: Entity,
        group_id: ClipGroupId,
        weight: f32,
    },
    Add {
        entity: Entity,
        source_id: SourceClipId,
        start_time: f32,
        speed: f32,
    },
}

impl ClipInstanceEvent {
    /// The entity whose schedule the event edits; selection and adds are not recorded in the history.
    fn edited_entity(&self) -> Option<Entity> {
        match self {
            ClipInstanceEvent::Move { entity, .. }
            | ClipInstanceEvent::TrimStart { entity, .. }
            | ClipInstanceEvent::TrimEnd { entity, .. }
            | ClipInstanceEvent::ToggleMute { entity, .. }
            | ClipInstanceEvent::Delete { entity, .. }
            | ClipInstanceEvent::SetWeight { entity, .. }
            | ClipInstanceEvent::SetBlendMode { entity, .. }
            | ClipInstanceEvent::SetExtrapolation { entity, .. }
            | ClipInstanceEvent::Duplicate { entity, .. }
            | ClipInstanceEvent::GroupCreate { entity, .. }
            | ClipInstanceEvent::GroupDelete { entity, .. }
            | ClipInstanceEvent::GroupAddInstance { entity, .. }
            | ClipInstanceEvent::GroupRemoveInstance { entity, .. }
            | ClipInstanceEvent::GroupToggleMute { entity, .. }
            | ClipInstanceEvent::GroupSetWeight { entity, .. } => Some(*entity),
            ClipInstanceEvent::Select { .. }
            | ClipInstanceEvent::Deselect
            | ClipInstanceEvent::Add { .. } => None,
        }
    }
}

impl UiCommand for ClipInstanceEvent {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        let events = [*self];
        let snapshots = collect_clip_schedule_snapshots(&events, world);
        apply_clip_instance_events(&events, world);
        record_schedule_changes(snapshots, world);
    }
}

fn collect_clip_schedule_snapshots(
    events: &[ClipInstanceEvent],
    world: &World,
) -> Vec<(Entity, ClipSchedule)> {
    let entities: HashSet<Entity> = events
        .iter()
        .filter_map(ClipInstanceEvent::edited_entity)
        .collect();

    entities
        .into_iter()
        .filter_map(|entity| {
            world
                .get_component::<ClipSchedule>(entity)
                .cloned()
                .map(|s| (entity, s))
        })
        .collect()
}

fn record_schedule_changes(snapshots: Vec<(Entity, ClipSchedule)>, world: &mut World) {
    let Some(mut edit_history) = world.get_resource_mut::<EditHistory>() else {
        return;
    };

    for (entity, before) in snapshots {
        let is_changed = world
            .get_component::<ClipSchedule>(entity)
            .is_some_and(|after| *after != before);
        if is_changed {
            edit_history.record(ClipScheduleEdit::new(entity, before, "clip schedule edit"));
        }
    }
}
