use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{
    BlendMode, ClipGroupId, ClipInstanceId, ClipTrackIndex, Extrapolation, SourceClipId,
};
use thyllore_vulkan_core::resource::GraphicsResources;

use super::apply_clip_instance_events;

#[derive(Clone, Debug, thyllore_history_core::EditLabel)]
pub enum ClipInstanceEvent {
    #[edit_label("Select clip instance")]
    Select {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    #[edit_label("Deselect clip instance")]
    Deselect,
    #[edit_label("Move clip")]
    Move {
        entity: Entity,
        instance_id: ClipInstanceId,
        new_start_time: f32,
        new_track: ClipTrackIndex,
    },
    #[edit_label("Trim clip start")]
    TrimStart {
        entity: Entity,
        instance_id: ClipInstanceId,
        new_clip_in: f32,
    },
    #[edit_label("Trim clip end")]
    TrimEnd {
        entity: Entity,
        instance_id: ClipInstanceId,
        new_clip_out: f32,
    },
    #[edit_label("Mute clip")]
    ToggleMute {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    #[edit_label("Delete clip instance")]
    Delete {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    #[edit_label("Set clip weight")]
    SetWeight {
        entity: Entity,
        instance_id: ClipInstanceId,
        weight: f32,
    },
    #[edit_label("Set clip blend mode")]
    SetBlendMode {
        entity: Entity,
        instance_id: ClipInstanceId,
        blend_mode: BlendMode,
    },
    #[edit_label("Set clip extrapolation")]
    SetExtrapolation {
        entity: Entity,
        instance_id: ClipInstanceId,
        extrapolation: Extrapolation,
    },
    #[edit_label("Duplicate clip instance")]
    Duplicate {
        entity: Entity,
        instance_id: ClipInstanceId,
    },
    #[edit_label("Create clip group")]
    GroupCreate { entity: Entity, name: String },
    #[edit_label("Delete clip group")]
    GroupDelete {
        entity: Entity,
        group_id: ClipGroupId,
    },
    #[edit_label("Add clip to group")]
    GroupAddInstance {
        entity: Entity,
        group_id: ClipGroupId,
        instance_id: ClipInstanceId,
    },
    #[edit_label("Remove clip from group")]
    GroupRemoveInstance {
        entity: Entity,
        group_id: ClipGroupId,
        instance_id: ClipInstanceId,
    },
    #[edit_label("Mute clip group")]
    GroupToggleMute {
        entity: Entity,
        group_id: ClipGroupId,
    },
    #[edit_label("Set clip group weight")]
    GroupSetWeight {
        entity: Entity,
        group_id: ClipGroupId,
        weight: f32,
    },
    #[edit_label("Add clip instance")]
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
