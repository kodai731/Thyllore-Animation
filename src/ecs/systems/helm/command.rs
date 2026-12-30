use thyllore_avatar_core::motion::seed::MotionSpec;

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::systems::phases::event_dispatch::avatar_setup::AvatarSetupEvent;
use crate::ecs::systems::phases::event_dispatch::camera::CameraEvent;
use crate::ecs::systems::phases::event_dispatch::camera_rig::CameraRigEvent;
use crate::ecs::systems::phases::event_dispatch::clip_instance::ClipInstanceEvent;
use crate::ecs::systems::phases::event_dispatch::edit_history::EditHistoryEvent;
use crate::ecs::systems::phases::event_dispatch::hierarchy::HierarchyEvent;
use crate::ecs::systems::phases::event_dispatch::scene::SceneEvent;
use crate::ecs::systems::phases::event_dispatch::timeline::TimelineEvent;
use crate::ecs::systems::CameraMotion;
use crate::ecs::systems::{remove_entity_trees, role_chain_requests};
use crate::ecs::world::{Entity, Visibility, World};
use crate::helm::components::tool_call::{ShotPreset, SpeedPreset, SpringTarget};
use thyllore_anim_core::editable::SourceClipId;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug, PartialEq, thyllore_history_core::EditLabel)]
pub enum HelmCommand {
    TakeScreenshot,
    Play,
    Pause,
    Stop,
    ToggleLoop,
    SetSpeed(f32),
    SetTime(f32),
    SelectEntity(Entity),
    Undo,
    Redo,
    SaveScene,
    SetEntityVisible(Entity, Visibility),
    RemoveSceneHeldEntity(Entity),
    MoveCameraToModel,
    ResetCamera,
    FocusOnEntity(Entity),
    CameraShot {
        preset: ShotPreset,
        speed: SpeedPreset,
        target: Option<Entity>,
    },
    #[edit_label("Add clip instance")]
    ClipInstanceAdd {
        entity: Entity,
        source_id: SourceClipId,
        start_time: f32,
        speed: f32,
    },
    CameraDirection {
        utterance: String,
        target: Option<Entity>,
    },
    ComposeMotion {
        entity: Entity,
        spec: MotionSpec,
        start_time: f32,
    },
    GenerateSprings(SpringTarget),
}

impl UiCommand for HelmCommand {
    fn apply(
        self: Box<Self>,
        world: &mut World,
        assets: &mut AssetStorage,
        graphics: &GraphicsResources,
    ) {
        match *self {
            HelmCommand::TakeScreenshot => {
                Box::new(CameraEvent::TakeScreenshot).apply(world, assets, graphics);
            }
            HelmCommand::Play => {
                Box::new(TimelineEvent::Play).apply(world, assets, graphics);
            }
            HelmCommand::Pause => {
                Box::new(TimelineEvent::Pause).apply(world, assets, graphics);
            }
            HelmCommand::Stop => {
                Box::new(TimelineEvent::Stop).apply(world, assets, graphics);
            }
            HelmCommand::ToggleLoop => {
                Box::new(TimelineEvent::ToggleLoop).apply(world, assets, graphics);
            }
            HelmCommand::SetSpeed(speed) => {
                Box::new(TimelineEvent::SetSpeed(speed)).apply(world, assets, graphics);
            }
            HelmCommand::SetTime(time) => {
                Box::new(TimelineEvent::SetTime(time)).apply(world, assets, graphics);
            }
            HelmCommand::SelectEntity(entity) => {
                Box::new(HierarchyEvent::SelectEntity(entity)).apply(world, assets, graphics);
            }
            HelmCommand::Undo => {
                Box::new(EditHistoryEvent::Undo).apply(world, assets, graphics);
            }
            HelmCommand::Redo => {
                Box::new(EditHistoryEvent::Redo).apply(world, assets, graphics);
            }
            HelmCommand::SaveScene => {
                Box::new(SceneEvent::SaveScene).apply(world, assets, graphics);
            }
            HelmCommand::SetEntityVisible(entity, visibility) => {
                Box::new(HierarchyEvent::SetEntityVisible(entity, visibility))
                    .apply(world, assets, graphics);
            }
            HelmCommand::RemoveSceneHeldEntity(entity) => {
                remove_entity_trees(world, &[entity]);
            }
            HelmCommand::MoveCameraToModel => {
                Box::new(CameraEvent::MoveCameraToModel).apply(world, assets, graphics);
            }
            HelmCommand::ResetCamera => {
                Box::new(CameraEvent::ResetCamera).apply(world, assets, graphics);
            }
            HelmCommand::FocusOnEntity(entity) => {
                Box::new(HierarchyEvent::SelectEntity(entity)).apply(world, assets, graphics);
                Box::new(CameraEvent::FrameSelection(CameraMotion::Eased))
                    .apply(world, assets, graphics);
            }
            HelmCommand::CameraShot {
                preset,
                speed,
                target,
            } => {
                Box::new(CameraRigEvent::Shot {
                    preset,
                    speed,
                    target,
                })
                .apply(world, assets, graphics);
            }
            HelmCommand::ClipInstanceAdd {
                entity,
                source_id,
                start_time,
                speed,
            } => {
                Box::new(ClipInstanceEvent::Add {
                    entity,
                    source_id,
                    start_time,
                    speed,
                })
                .apply(world, assets, graphics);
            }
            HelmCommand::CameraDirection { utterance, target } => {
                Box::new(CameraRigEvent::Direction { utterance, target })
                    .apply(world, assets, graphics);
            }
            HelmCommand::ComposeMotion {
                entity,
                spec,
                start_time,
            } => {
                let source_id = match crate::ecs::systems::motion_seed_systems::compose_new_clip(
                    world, assets, &spec,
                ) {
                    Ok(id) => id,
                    Err(e) => {
                        log_warn!("compose_motion {}: {}", spec, e);
                        return;
                    }
                };
                Box::new(ClipInstanceEvent::Add {
                    entity,
                    source_id,
                    start_time,
                    speed: 1.0,
                })
                .apply(world, assets, graphics);
            }
            HelmCommand::GenerateSprings(target) => {
                for request in role_chain_requests(world, target.submesh_role()) {
                    Box::new(AvatarSetupEvent::GenerateChainBones { request })
                        .apply(world, assets, graphics);
                }
            }
        }
    }
}
