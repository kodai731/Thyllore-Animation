use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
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

impl UiCommand for ClipInstanceEvent {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        apply_clip_instance_events(&[*self], world);
    }
}
