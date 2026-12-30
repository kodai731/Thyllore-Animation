use crate::asset::AssetStorage;
use crate::ecs::component::ClipSchedule;
use crate::ecs::events::UiCommandQueue;
use crate::ecs::resource::{
    BatchAnimEdit, BoneAxis, ClipLibrary, PendingBatchAnimEdits, TimelineState,
};
use crate::ecs::systems::model_load_systems::is_model_load_pending;
use crate::ecs::systems::phases::event_dispatch::clip_instance::ClipInstanceEvent;
use crate::ecs::systems::phases::event_dispatch::scalar_curve::{
    dispatch_scalar_clip_events, ScalarCurveEvent,
};
use crate::ecs::systems::{
    delete_library_clip, discard_clip_of_open_scope, note_edit, RecordedClipDeletion,
};
use crate::ecs::world::World;

use thyllore_anim_core::editable::PropertyType;
use thyllore_avatar_core::motion::seed::MotionSpec;

use crate::ecs::systems::{compose_into_clip, insert_bone_key};

fn insert_bone_key_into_current_clip(
    world: &mut World,
    assets: &mut AssetStorage,
    bone_name: &str,
    axis: BoneAxis,
    time: f32,
    value: f32,
) {
    let Some(clip_id) = world.resource::<TimelineState>().current_clip_id else {
        return;
    };
    insert_bone_key(world, assets, clip_id, bone_name, axis, time, value);
}

fn remove_clip_by_name(world: &mut World, assets: &mut AssetStorage, name: &str) {
    let Some(source_id) = world.resource::<ClipLibrary>().find_source_by_name(name) else {
        return;
    };
    let is_created_by_open_scope = world
        .resource::<ClipLibrary>()
        .is_created_in_open_journal(source_id);
    if is_created_by_open_scope {
        discard_clip_of_open_scope(world, assets, source_id);
        return;
    }

    let clip_before_scope = world
        .resource_mut::<ClipLibrary>()
        .take_clip_before_open_journal(source_id);
    let Some((removed, effects)) = delete_library_clip(world, assets, source_id) else {
        return;
    };

    note_edit(
        world,
        RecordedClipDeletion::new(
            source_id,
            clip_before_scope.unwrap_or(removed),
            effects,
            "replace clip",
        ),
    );
}

crate::dispatch_prep_hook!("batch_anim_edits", batch_apply_pending_anim_edits);

/// The edits wait for the scene's model, whose skeleton and clips they may name, and for the commands
/// sent before them, which may add that model.
pub fn batch_apply_pending_anim_edits(world: &mut World, assets: &mut AssetStorage) {
    let is_command_waiting = world
        .get_resource::<UiCommandQueue>()
        .is_some_and(|commands| !commands.is_empty());
    if is_command_waiting || is_model_load_pending(world) {
        return;
    }
    let Some(pending) = world.remove_resource::<PendingBatchAnimEdits>() else {
        return;
    };

    batch_apply_anim_edits(world, assets, &pending.edits);
}

pub fn batch_apply_anim_edits(
    world: &mut World,
    assets: &mut AssetStorage,
    edits: &[BatchAnimEdit],
) {
    crate::ecs::systems::humanoid_rig_systems::sync_humanoid_rig(world, assets);

    for edit in edits {
        match edit {
            BatchAnimEdit::DebugKeys { seed } => apply_debug_keys(world, assets, *seed),
            BatchAnimEdit::Key {
                property_type,
                time,
                value,
            } => apply_key(world, assets, *property_type, *time, *value),
            BatchAnimEdit::BoneKey {
                bone_name,
                axis,
                time,
                value,
            } => insert_bone_key_into_current_clip(world, assets, bone_name, *axis, *time, *value),
            BatchAnimEdit::Compose { spec } => apply_compose(world, assets, spec),
            BatchAnimEdit::KeyAtPlayhead { property_type } => {
                apply_key_at_playhead(world, assets, *property_type)
            }
            BatchAnimEdit::TrimEnd { seconds } => apply_trim_end(world, assets, *seconds),
            BatchAnimEdit::NewClip { name } => apply_new_clip(world, assets, name),
            BatchAnimEdit::Template { path } => apply_template(world, assets, path),
            BatchAnimEdit::Save { path } => apply_save(world, path),
            BatchAnimEdit::Clear => apply_clear(world, assets),
            BatchAnimEdit::CopilotExtend {
                bone_name,
                axis,
                time,
                frames,
            } => apply_copilot_extend(world, assets, bone_name, *axis, *time, *frames),
        }
    }

    crate::ecs::systems::request_bake_scan(world);
}

fn apply_debug_keys(world: &mut World, assets: &mut AssetStorage, seed: u64) {
    dispatch_scalar_clip_events(
        &[ScalarCurveEvent::InsertScalarDebugKeys { seed }],
        world,
        assets,
    );
}

fn apply_key(
    world: &mut World,
    assets: &mut AssetStorage,
    property_type: PropertyType,
    time: f32,
    value: f32,
) {
    let previous_time = {
        let mut timeline = world.resource_mut::<TimelineState>();
        let previous = timeline.current_time;
        timeline.current_time = time;
        previous
    };
    dispatch_scalar_clip_events(
        &[ScalarCurveEvent::InsertScalarKey {
            property_type,
            value,
        }],
        world,
        assets,
    );
    world.resource_mut::<TimelineState>().current_time = previous_time;
}

fn apply_compose(world: &mut World, assets: &mut AssetStorage, spec: &MotionSpec) {
    let Some(clip_id) = world.resource::<TimelineState>().current_clip_id else {
        log_warn!("compose {}: no current clip", spec.motion);
        return;
    };
    if let Err(e) = compose_into_clip(world, assets, clip_id, spec) {
        log_warn!("compose {}: {}", spec.motion, e);
    }
}

fn apply_key_at_playhead(
    world: &mut World,
    assets: &mut AssetStorage,
    property_type: PropertyType,
) {
    dispatch_scalar_clip_events(
        &[ScalarCurveEvent::InsertScalarKeyAtPlayhead { property_type }],
        world,
        assets,
    );
}

fn apply_trim_end(world: &mut World, assets: &mut AssetStorage, seconds: f32) {
    use crate::ecs::systems::{ensure_entity_clip, resolve_selected_scalar_entity};
    let Some((entity, domain)) = resolve_selected_scalar_entity(world) else {
        return;
    };
    let clip_id = ensure_entity_clip(world, assets, entity, domain);
    let Some(instance_id) = world.get_component::<ClipSchedule>(entity).and_then(|s| {
        s.instances
            .iter()
            .find(|i| i.source_id == clip_id)
            .map(|i| i.instance_id)
    }) else {
        return;
    };
    crate::ecs::systems::phases::event_dispatch::clip_instance::apply_clip_instance_events(
        &[ClipInstanceEvent::TrimEnd {
            entity,
            instance_id,
            new_clip_out: seconds,
        }],
        world,
    );
}

fn apply_new_clip(world: &mut World, assets: &mut AssetStorage, name: &str) {
    let clip = crate::ecs::systems::new_empty_clip(name);
    let id = crate::ecs::systems::clip_library_register_and_activate(
        &mut world.resource_mut::<ClipLibrary>(),
        assets,
        clip,
    );
    world.resource_mut::<TimelineState>().current_clip_id = Some(id);
}

fn apply_template(world: &mut World, assets: &mut AssetStorage, path: &std::path::Path) {
    let mut loaded = match crate::scene::load_animation_clip(path) {
        Ok(c) => c,
        Err(e) => {
            log_warn!("template {} failed: {}", path.display(), e);
            return;
        }
    };
    if let Some(table) = crate::ecs::systems::engine_bone_name_to_id(world, assets) {
        thyllore_anim_core::editable::clip_remap_bone_ids(&mut loaded, &table);
    }
    remove_clip_by_name(world, assets, &loaded.name);
    let id = crate::ecs::systems::clip_library_register_and_activate(
        &mut world.resource_mut::<ClipLibrary>(),
        assets,
        loaded,
    );
    world.resource_mut::<TimelineState>().current_clip_id = Some(id);
}

fn apply_save(world: &mut World, path: &std::path::Path) {
    let current_clip_id = world.resource::<TimelineState>().current_clip_id;
    let Some(clip_id) = current_clip_id else {
        log_warn!("save {}: no current clip", path.display());
        return;
    };
    let lib = world.resource::<ClipLibrary>();
    let Some(clip) = lib.get(clip_id) else {
        log_warn!("save {}: clip id {} not found", path.display(), clip_id);
        return;
    };
    if let Err(e) = crate::scene::save_animation_clip(path, clip) {
        log_warn!("save {} failed: {}", path.display(), e);
    }
}

fn apply_clear(world: &mut World, assets: &mut AssetStorage) {
    dispatch_scalar_clip_events(&[ScalarCurveEvent::ClearScalarKeys], world, assets);
}

#[cfg(feature = "ml")]
fn apply_copilot_extend(
    world: &mut World,
    assets: &mut AssetStorage,
    bone_name: &str,
    axis: BoneAxis,
    time: f32,
    frames: usize,
) {
    if let Err(e) = try_apply_copilot_extend(world, assets, bone_name, axis, time, frames) {
        log_warn!("copilot_extend: {:#}", e);
    }
}

#[cfg(feature = "ml")]
fn try_apply_copilot_extend(
    world: &mut World,
    assets: &mut AssetStorage,
    bone_name: &str,
    axis: BoneAxis,
    time: f32,
    frames: usize,
) -> anyhow::Result<()> {
    use anyhow::Context;

    let Some(clip_id) = world.resource::<TimelineState>().current_clip_id else {
        return Ok(());
    };
    let mut lib = world.resource_mut::<ClipLibrary>();
    let Some(clip) = lib.get_mut(clip_id) else {
        return Ok(());
    };

    let model_path = crate::ml::resolve_curve_copilot_model_path()
        .context("curve copilot model not found, skipping")?;
    let mut session =
        thyllore_ml_core::v2::inference::V2CurveCopilotSession::from_onnx_path(&model_path)
            .context("failed to load model")?;
    let table = crate::ecs::systems::engine_bone_name_to_id(world, assets)
        .context("no bone name table available, skipping")?;
    let &bone_id = table
        .get(bone_name)
        .with_context(|| format!("bone {} is not on this model", bone_name))?;

    let track = if let Some(t) = clip.get_track_mut(bone_id) {
        t
    } else {
        clip.add_track(bone_id, bone_name.to_string())
    };

    let curve = match axis {
        BoneAxis::RotationX => &mut track.rotation_x,
        BoneAxis::RotationY => &mut track.rotation_y,
        BoneAxis::RotationZ => &mut track.rotation_z,
        BoneAxis::TranslationX => &mut track.translation_x,
        BoneAxis::TranslationY => &mut track.translation_y,
        BoneAxis::TranslationZ => &mut track.translation_z,
    };

    match crate::ecs::systems::curve_copilot::copilot_extend_curve(
        &mut session,
        curve,
        time,
        frames,
    ) {
        Ok(count) => {
            log!("copilot_extend: added {} keys", count);
            let last_time = curve.keyframes.last().map(|k| k.time).unwrap_or(0.0);
            if last_time > clip.duration {
                clip.duration = last_time;
            }
            lib.mark_dirty(clip_id);
        }
        Err(e) => log_warn!("copilot_extend failed: {}", e),
    }
    Ok(())
}

#[cfg(not(feature = "ml"))]
fn apply_copilot_extend(
    _world: &mut World,
    _assets: &mut AssetStorage,
    _bone_name: &str,
    _axis: BoneAxis,
    _time: f32,
    _frames: usize,
) {
    log_warn!("copilot_extend: ml feature is disabled, skipping");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::{EditHistory, HistoryCommand};
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::systems::{
        clip_library_register_and_activate, find_entity_clip_id, run_edit_scope,
        schedule_entity_clip,
    };
    use thyllore_anim_core::editable::EditableAnimationClip;

    #[test]
    fn undo_gives_back_the_clip_a_template_of_its_name_replaced() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        world.insert_resource(EditHistory::new(8));
        let model = world.spawn();
        let replaced_clip = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            EditableAnimationClip::new(0, "walk".to_string()),
        );
        schedule_entity_clip(&mut world, model, replaced_clip);

        remove_clip_by_name(&mut world, &mut assets, "walk");
        assert!(world.resource::<ClipLibrary>().get(replaced_clip).is_none());

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        assert!(world.resource::<ClipLibrary>().get(replaced_clip).is_some());
        assert_eq!(find_entity_clip_id(&world, model), Some(replaced_clip));
    }

    #[test]
    fn a_clip_edited_and_replaced_in_one_scope_returns_as_it_was_before_the_edit() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        world.insert_resource(EditHistory::new(8));
        let duration_before_edit = 1.0;
        let mut clip = EditableAnimationClip::new(0, "walk".to_string());
        clip.duration = duration_before_edit;
        let edited_clip = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            clip,
        );

        run_edit_scope(&mut world, "batch_anim_edits", |world| {
            if let Some(clip) = world.resource_mut::<ClipLibrary>().get_mut(edited_clip) {
                clip.duration = 2.0;
            }
            remove_clip_by_name(world, &mut assets, "walk");
            apply_new_clip(world, &mut assets, "walk");
        });
        assert!(world.resource::<ClipLibrary>().get(edited_clip).is_none());

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let duration_after_undo = world
            .resource::<ClipLibrary>()
            .get(edited_clip)
            .map(|clip| clip.duration);
        assert_eq!(duration_after_undo, Some(duration_before_edit));
        assert_eq!(world.resource::<ClipLibrary>().all_clip_ids().count(), 1);

        apply_history(&mut world, &mut assets, HistoryCommand::Redo);
        assert!(world.resource::<ClipLibrary>().get(edited_clip).is_none());
        assert_eq!(world.resource::<ClipLibrary>().all_clip_ids().count(), 1);

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        assert!(world.resource::<ClipLibrary>().get(edited_clip).is_some());
    }

    #[test]
    fn undo_leaves_no_clip_that_the_same_scope_created_and_replaced() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(TimelineState::default());
        world.insert_resource(EditHistory::new(8));

        run_edit_scope(&mut world, "batch_anim_edits", |world| {
            apply_new_clip(world, &mut assets, "walk");
            remove_clip_by_name(world, &mut assets, "walk");
            apply_new_clip(world, &mut assets, "walk");
        });
        assert_eq!(world.resource::<ClipLibrary>().all_clip_ids().count(), 1);

        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        assert_eq!(world.resource::<ClipLibrary>().all_clip_ids().count(), 0);

        apply_history(&mut world, &mut assets, HistoryCommand::Redo);
        assert_eq!(world.resource::<ClipLibrary>().all_clip_ids().count(), 1);
    }
}
