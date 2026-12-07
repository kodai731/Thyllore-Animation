use crate::ecs::resource::{
    AssetEditCommand, AssetEditQueue, ClipLibrary, OutputCommand, OutputQueue, ScaleHistory,
};
use crate::ecs::systems::avatar_export_systems::dump_morph_track_samples;
use crate::ecs::systems::batch_run_systems::{unit_action_parse, BatchAction};
use crate::ecs::systems::model_load_systems::find_active_model_entity;
use crate::ecs::systems::phases::event_dispatch::avatar_setup::AvatarSetupEvent;
use crate::ecs::systems::spring_bone_bake_systems::find_clip_model;
use crate::ecs::systems::{model_scale_edit, validate_scale_factor};
use crate::ecs::world::World;
use anyhow::{anyhow, Result};
use std::path::PathBuf;
use thyllore_anim_core::editable::SourceClipId;

#[derive(Debug)]
pub(super) struct ApplyModelScale {
    factor: f32,
}

impl BatchAction for ApplyModelScale {
    fn name(&self) -> &'static str {
        "apply_model_scale"
    }
    fn apply(&self, world: &mut World) {
        let Some(model) = find_active_model_entity(world) else {
            msg_error!("apply_model_scale: select the model to scale");
            return;
        };

        let edit = model_scale_edit(world, model, self.factor);
        world
            .resource_mut::<AssetEditQueue>()
            .push(AssetEditCommand::ApplyModelScale {
                edit,
                history: ScaleHistory::Record,
            });
    }
}

pub(super) fn apply_model_scale_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("apply_model_scale=")?.trim();
    Some(
        spec.parse::<f32>()
            .map_err(|_| anyhow!("apply_model_scale expects apply_model_scale=<factor>"))
            .and_then(|factor| {
                validate_scale_factor(factor)?;
                Ok(Box::new(ApplyModelScale { factor }) as Box<dyn BatchAction>)
            }),
    )
}

#[derive(Debug, Default)]
pub(super) struct ExportUnityAvatar;

impl BatchAction for ExportUnityAvatar {
    fn name(&self) -> &'static str {
        "export_unity_avatar"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(AvatarSetupEvent::ExportUnityAvatar);
    }
}

#[derive(Debug, Default)]
pub(super) struct DumpMorphTrackSamples;

impl BatchAction for DumpMorphTrackSamples {
    fn name(&self) -> &'static str {
        "dump_morph_track_samples"
    }
    fn apply(&self, world: &mut World) {
        dump_morph_track_samples(world);
    }
}

#[derive(Debug)]
pub(super) struct ExportModelFbx {
    path: PathBuf,
}

impl BatchAction for ExportModelFbx {
    fn name(&self) -> &'static str {
        "export_model_fbx"
    }
    fn apply(&self, world: &mut World) {
        world
            .resource_mut::<OutputQueue>()
            .push(OutputCommand::ExportModelFbx {
                path: self.path.clone(),
            });
    }
}

pub(super) fn export_model_fbx_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("export_model_fbx=")?.trim();
    if spec.is_empty() {
        return Some(Err(anyhow!(
            "export_model_fbx expects export_model_fbx=<path.fbx>"
        )));
    }
    Some(Ok(Box::new(ExportModelFbx {
        path: PathBuf::from(spec),
    })))
}

#[derive(Debug)]
pub(super) struct ExportClipFbx {
    pub(super) clip_name: String,
    pub(super) path: PathBuf,
}

impl BatchAction for ExportClipFbx {
    fn name(&self) -> &'static str {
        "export_clip_fbx"
    }
    fn apply(&self, world: &mut World) {
        let source_id = match find_exported_clip(world, &self.clip_name) {
            Ok(source_id) => source_id,
            Err(e) => {
                msg_error!("export_clip_fbx: {}", e);
                return;
            }
        };

        world
            .resource_mut::<OutputQueue>()
            .push(OutputCommand::ExportClipFbx {
                source_id,
                path: self.path.clone(),
            });
    }
}

pub(super) fn export_clip_fbx_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("export_clip_fbx=")?;
    Some(export_clip_fbx_spec_parse(spec).map(|action| Box::new(action) as Box<dyn BatchAction>))
}

/// The edited model exports its own clips and user clips, never a clip of another model.
fn find_exported_clip(world: &World, clip_name: &str) -> Result<SourceClipId> {
    let named_clips = world
        .resource::<ClipLibrary>()
        .find_sources_by_name(clip_name);
    if named_clips.is_empty() {
        return Err(anyhow!("no clip named '{}'", clip_name));
    }

    let edited_model = find_active_model_entity(world);
    let exportable_clips: Vec<SourceClipId> = named_clips
        .iter()
        .copied()
        .filter(|clip_id| {
            let clip_model = find_clip_model(world, *clip_id);
            clip_model.is_none() || clip_model == edited_model
        })
        .collect();
    match exportable_clips[..] {
        [only_clip] => Ok(only_clip),
        _ => Err(anyhow!(
            "clips {:?} named '{}' do not name one clip of the edited model; select the model whose clip to export",
            named_clips,
            clip_name
        )),
    }
}

pub(super) fn export_clip_fbx_spec_parse(spec: &str) -> Result<ExportClipFbx> {
    let (clip_name, path) = split_clip_name_and_path(spec)
        .map(|(clip_name, path)| (clip_name.trim(), path.trim()))
        .filter(|(clip_name, path)| !clip_name.is_empty() && !path.is_empty())
        .ok_or_else(|| anyhow!("export_clip_fbx expects export_clip_fbx=<clip name>:<path.fbx>"))?;

    Ok(ExportClipFbx {
        clip_name: clip_name.to_string(),
        path: PathBuf::from(path),
    })
}

/// A clip name may hold ':', so the path starts after the last one that is not a Windows drive's.
fn split_clip_name_and_path(spec: &str) -> Option<(&str, &str)> {
    let (clip_name, path) = spec.rsplit_once(':')?;

    match clip_name.rsplit_once(':') {
        Some((name_before_drive, drive)) if is_windows_drive_path(drive.trim(), path) => {
            Some((name_before_drive, &spec[name_before_drive.len() + 1..]))
        }
        _ => Some((clip_name, path)),
    }
}

fn is_windows_drive_path(drive: &str, path_after_drive: &str) -> bool {
    let is_drive_letter = drive.len() == 1 && drive.chars().all(|c| c.is_ascii_alphabetic());

    cfg!(windows) && is_drive_letter && path_after_drive.starts_with(['\\', '/'])
}

crate::batch_action!("apply_model_scale", apply_model_scale_parse);
crate::batch_action!(
    "export_unity_avatar",
    unit_action_parse::<ExportUnityAvatar>
);
crate::batch_action!(
    "dump_morph_track_samples",
    unit_action_parse::<DumpMorphTrackSamples>
);
crate::batch_action!("export_model_fbx", export_model_fbx_parse);
crate::batch_action!("export_clip_fbx", export_clip_fbx_parse);
