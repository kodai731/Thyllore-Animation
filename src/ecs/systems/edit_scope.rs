use std::any::TypeId;
use std::collections::BTreeSet;

use crate::ecs::resource::{
    ClipEdit, ClipLibrary, ClipOrigin, ClipPresence, ClipRevision, EditGesture, EditHistory,
    MouseInput, RemovedClip, ShownClip, ShownClipAtScopeOpen, TimelineState,
};
use crate::ecs::systems::EntityPresence;
use crate::ecs::world::{Entity, Parent, World};
use crate::ecs::{SceneEdit, SceneEditFamily, SceneEntry};
use thyllore_anim_core::editable::{SourceClip, SourceClipId};
use thyllore_history_core::{EditTarget, GestureId, GestureKey, HistoryEntry, HistoryGroup};

/// Runs one edit and records what it wrote as one history entry named `description`.
pub fn run_edit_scope<T>(
    world: &mut World,
    description: &'static str,
    edit: impl FnOnce(&mut World) -> T,
) -> T {
    open_edit_scope(world);
    let outcome = edit(world);
    close_edit_scope(world, description);

    outcome
}

pub fn open_edit_scope(world: &mut World) {
    world.open_edit_journal();
    if let Some(mut clip_library) = world.get_resource_mut::<ClipLibrary>() {
        clip_library.open_journal();
    }
    world.insert_resource(ShownClipAtScopeOpen(find_shown_clip(world)));
}

fn find_shown_clip(world: &World) -> Option<SourceClipId> {
    world.get_resource::<TimelineState>()?.current_clip_id
}

/// The clip on display at both ends of the scope, also when they are the same clip: the timeline may
/// show another one by the time the entry is undone. `None` in a world without a timeline.
fn build_shown_clip_entry(
    world: &World,
    shown_at_open: Option<SourceClipId>,
    description: &'static str,
) -> Option<ShownClip> {
    let shown_at_close = world.get_resource::<TimelineState>()?.current_clip_id;

    Some(ShownClip::across(
        shown_at_open,
        shown_at_close,
        description,
    ))
}

/// Turns what the scope wrote into one entry; a scope that changed nothing leaves the history as it is.
pub fn close_edit_scope(world: &mut World, description: &'static str) {
    let Some(written) = close_scope_journals(world, description) else {
        return;
    };

    let targets = written.targets;
    let scope_gesture = take_gesture_id(world)
        .filter(|_| written.is_gesture_step)
        .map(|gesture| GestureKey { gesture, targets });
    let (description, gesture) = match written.lone_noted_entry {
        Some(noted) => (noted.description, noted.gesture),
        None => (description, scope_gesture),
    };

    let group = HistoryGroup::of_entries(description, written.entries);
    let entry: SceneEntry = match gesture {
        Some(gesture) => Box::new(group.with_gesture(gesture)),
        None => Box::new(group),
    };
    record_entry(world, entry);
}

/// Takes back what the open scope wrote, for a command that failed and must leave the scene as it found
/// it: the history stays as it was, and what the scope added waits for its release like an entry that left.
pub fn roll_back_edit_scope(scene: &mut SceneEdit) -> anyhow::Result<()> {
    const ROLL_BACK_DESCRIPTION: &str = "Roll back";

    let shown_at_open = scene
        .world
        .get_resource::<ShownClipAtScopeOpen>()
        .map(|shown| shown.0);
    let Some(written) = close_scope_journals(scene.world, ROLL_BACK_DESCRIPTION) else {
        return Ok(());
    };

    let mut taken_back: SceneEntry = Box::new(HistoryGroup::of_entries(
        ROLL_BACK_DESCRIPTION,
        written.entries,
    ));
    let swapped = taken_back.swap(scene);
    if let Some(mut history) = scene.world.get_resource_mut::<EditHistory>() {
        history.release_entries(vec![taken_back]);
    }
    if let (Some(shown_at_open), Some(mut timeline)) = (
        shown_at_open,
        scene.world.get_resource_mut::<TimelineState>(),
    ) {
        timeline.replace_shown_clip(shown_at_open);
    }

    swapped
}

/// What a closed scope left: its entries in the order of the writes, the clip on display included.
struct WrittenByScope {
    entries: Vec<SceneEntry>,
    targets: BTreeSet<EditTarget>,
    lone_noted_entry: Option<NotedEntryIdentity>,
    is_gesture_step: bool,
}

/// What the history calls an entry an edit noted and the gesture it is a step of; the entry of a scope
/// that wrote nothing else keeps both.
struct NotedEntryIdentity {
    description: &'static str,
    gesture: Option<GestureKey>,
}

fn find_lone_noted_entry(
    entries: &[SceneEntry],
    has_noted_entries: bool,
) -> Option<NotedEntryIdentity> {
    let [entry] = entries else {
        return None;
    };

    has_noted_entries.then(|| NotedEntryIdentity {
        description: entry.description(),
        gesture: entry.gesture().cloned(),
    })
}

/// `None` for a scope that is not open or that changed nothing.
fn close_scope_journals(world: &mut World, description: &'static str) -> Option<WrittenByScope> {
    let shown_at_open = world.remove_resource::<ShownClipAtScopeOpen>();
    let closed = world.close_edit_journal()?.close(world, description);
    let clips_before = world
        .get_resource_mut::<ClipLibrary>()
        .map(|mut clip_library| clip_library.close_journal())
        .unwrap_or_default();

    let contents_owners: Vec<Entity> = closed
        .spawned
        .iter()
        .chain(&closed.contents_owners)
        .copied()
        .collect();
    let spawned_roots = find_spawned_roots(world, &closed.spawned, &closed.contents_owners);
    let is_gesture_step = !closed.has_noted_entries && spawned_roots.is_empty();
    let mut targets = closed.targets;
    let mut entries: Vec<SceneEntry> = Vec::new();

    if !spawned_roots.is_empty() {
        entries.push(Box::new(EntityPresence::attached(
            spawned_roots,
            description,
        )));
    }
    entries.extend(closed.entries);
    for (clip_id, clip_before) in clips_before {
        if is_clip_held_with_contents(world, clip_id, clip_before.as_ref(), &contents_owners) {
            continue;
        }
        let Some(entry) = build_clip_entry(world, clip_id, clip_before, description) else {
            continue;
        };
        entries.push(entry);
        targets.insert(EditTarget {
            owner: clip_id,
            kind: TypeId::of::<SourceClip>(),
        });
    }

    if entries.is_empty() {
        return None;
    }
    let lone_noted_entry = find_lone_noted_entry(&entries, closed.has_noted_entries);
    let shown_clip_entry = shown_at_open
        .and_then(|shown_at_open| build_shown_clip_entry(world, shown_at_open.0, description));
    if let Some(shown_clip_entry) = shown_clip_entry {
        entries.push(Box::new(shown_clip_entry));
    }

    Some(WrittenByScope {
        entries,
        targets,
        lone_noted_entry,
        is_gesture_step,
    })
}

/// A clip a model's file brought leaves and returns with the contents of its model, which an entry of
/// the scope holds.
fn is_clip_held_with_contents(
    world: &World,
    clip_id: SourceClipId,
    clip_before: Option<&RemovedClip>,
    contents_owners: &[Entity],
) -> bool {
    let owner_before = clip_before.and_then(|clip| match clip.origin {
        ClipOrigin::Model(load) => Some(load.owner()),
        ClipOrigin::Bake | ClipOrigin::User => None,
    });
    let owner_now = world
        .get_resource::<ClipLibrary>()
        .and_then(|clip_library| clip_library.model_clip_owner(clip_id));

    [owner_before, owner_now]
        .into_iter()
        .flatten()
        .any(|owner| contents_owners.contains(&owner))
}

/// Hands the entry an edit made by itself to the open scope, or to the history when no scope is open.
pub fn note_edit(world: &World, entry: impl HistoryEntry<SceneEditFamily>) {
    if let Some(unscoped_entry) = world.note_edit_entry(Box::new(entry)) {
        record_entry(world, unscoped_entry);
    }
}

pub(crate) fn record_entry(world: &World, entry: SceneEntry) {
    log!("History entry: {}", entry.description());
    if let Some(mut history) = world.get_resource_mut::<EditHistory>() {
        history.record_boxed(entry);
    }
}

/// Runs `edit` without capturing what it writes: for state another entry of the scope already covers,
/// and for writes that are not the user's (opening a scene, mirroring an asset).
pub fn without_history<T>(world: &mut World, edit: impl FnOnce(&mut World) -> T) -> T {
    pause_history(world);
    let outcome = edit(world);
    resume_history(world);

    outcome
}

pub fn scene_without_history<T>(
    scene: &mut SceneEdit,
    edit: impl FnOnce(&mut SceneEdit) -> T,
) -> T {
    pause_history(scene.world);
    let outcome = edit(scene);
    resume_history(scene.world);

    outcome
}

pub(crate) fn pause_history(world: &mut World) {
    world.pause_edit_journal();
    if let Some(mut clip_library) = world.get_resource_mut::<ClipLibrary>() {
        clip_library.pause_journal();
    }
}

pub(crate) fn resume_history(world: &mut World) {
    world.resume_edit_journal();
    if let Some(mut clip_library) = world.get_resource_mut::<ClipLibrary>() {
        clip_library.resume_journal();
    }
}

/// Once per frame, before the edits of the frame: a gesture lasts while the pointer stays pressed and through
/// the frame after its release, whose commands the last pressed frame sent.
pub fn advance_edit_gesture(world: &World) {
    let Some(mut gesture) = world.get_resource_mut::<EditGesture>() else {
        return;
    };
    let is_pointer_held = world
        .get_resource::<MouseInput>()
        .is_some_and(|mouse| mouse.left_pressed);

    let is_pressed_this_frame = is_pointer_held && !gesture.was_pointer_held;
    if is_pressed_this_frame {
        gesture.current = GestureId(gesture.current.0 + 1);
    }
    gesture.is_continuing = is_pointer_held || gesture.was_pointer_held;
    gesture.was_pointer_held = is_pointer_held;
}

/// The key of an edit that records itself: its steps within one pointer gesture stay one entry.
pub(crate) fn find_gesture_key(world: &World, target: EditTarget) -> Option<GestureKey> {
    let gesture = take_gesture_id(world)?;

    Some(GestureKey {
        gesture,
        targets: BTreeSet::from([target]),
    })
}

fn take_gesture_id(world: &World) -> Option<GestureId> {
    let mut gesture = world.get_resource_mut::<EditGesture>()?;
    if !gesture.is_continuing {
        gesture.current = GestureId(gesture.current.0 + 1);
    }

    Some(gesture.current)
}

/// The spawned entities that hang under no other spawned entity and under no entity whose contents an
/// entry of the scope holds.
fn find_spawned_roots(
    world: &World,
    spawned: &[Entity],
    contents_owners: &[Entity],
) -> Vec<Entity> {
    spawned
        .iter()
        .copied()
        .filter(|entity| {
            world.get_component::<Parent>(*entity).is_none_or(|parent| {
                spawned.binary_search(&parent.0).is_err() && !contents_owners.contains(&parent.0)
            })
        })
        .collect()
}

pub(crate) fn build_clip_entry(
    world: &World,
    clip_id: SourceClipId,
    clip_before: Option<RemovedClip>,
    description: &'static str,
) -> Option<SceneEntry> {
    let clip_library = world.get_resource::<ClipLibrary>()?;
    let clip_now = clip_library.get(clip_id);

    match (clip_before, clip_now) {
        (None, None) => None,
        (None, Some(_)) => Some(Box::new(ClipPresence::added(clip_id, description))),
        (Some(removed), None) => Some(Box::new(ClipPresence::removed(
            clip_id,
            removed,
            description,
        ))),
        (Some(before), Some(now)) => {
            let is_unchanged = *now == before.source.editable_clip
                && clip_library.origin(clip_id) == before.origin;
            if is_unchanged {
                return None;
            }

            let revision_before = ClipRevision {
                clip: before.source.editable_clip,
                origin: before.origin,
            };
            Some(Box::new(ClipEdit::new(
                clip_id,
                revision_before,
                description,
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset::AssetStorage;
    use crate::ecs::resource::{HistoryCommand, HistoryQueue, UiToast};
    use crate::ecs::systems::clip_library_register_and_activate;
    use crate::ecs::systems::edit_history_systems::test_support::apply_history;
    use crate::ecs::world::{GlobalTransform, Name};
    use thyllore_anim_core::editable::EditableAnimationClip;

    #[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
    struct ProbeSetting(u32);

    #[derive(Clone, Debug, PartialEq, thyllore_history_core::Unrecorded)]
    #[unrecorded(view)]
    struct ProbeSelection(u32);

    fn scope_world() -> (World, AssetStorage) {
        let mut world = World::new();
        world.insert_resource(EditHistory::new(8));
        world.insert_resource(HistoryQueue::default());
        world.insert_resource(UiToast::default());
        world.insert_resource(ClipLibrary::new());
        world.insert_resource(EditGesture::default());
        world.insert_resource(ProbeSetting(1));
        world.insert_resource(ProbeSelection(1));
        (world, AssetStorage::default())
    }

    fn spawn_named(world: &mut World, name: &str) -> Entity {
        let entity = world.spawn();
        world.insert_component(entity, Name(name.to_string()));
        world.insert_component(entity, GlobalTransform::default());
        entity
    }

    fn name_of(world: &World, entity: Entity) -> Option<String> {
        world
            .get_component::<Name>(entity)
            .map(|name| name.0.clone())
    }

    fn rename(world: &mut World, entity: Entity, name: &str) {
        world.get_component_mut::<Name>(entity).expect("name").0 = name.to_string();
    }

    fn undo_count(world: &World) -> usize {
        world.resource::<EditHistory>().undo_descriptions().len()
    }

    #[test]
    fn a_component_edit_in_a_scope_is_undone_to_the_value_before_and_redone_to_the_value_after() {
        let (mut world, mut assets) = scope_world();
        let entity = spawn_named(&mut world, "before");

        run_edit_scope(&mut world, "rename", |world| rename(world, entity, "after"));
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let name_after_undo = name_of(&world, entity);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(name_after_undo.as_deref(), Some("before"));
        assert_eq!(name_of(&world, entity).as_deref(), Some("after"));
        assert_eq!(
            world.resource::<EditHistory>().undo_descriptions(),
            ["rename"]
        );
    }

    #[test]
    fn a_selection_made_in_a_scope_is_undone_to_the_selection_before_and_redone() {
        use crate::ecs::resource::EntitySelection;
        use crate::ecs::systems::hierarchy_systems::hierarchy_select;

        let (mut world, mut assets) = scope_world();
        world.insert_resource(EntitySelection::default());
        let first = spawn_named(&mut world, "first");
        let second = spawn_named(&mut world, "second");
        let selected = |world: &World| world.resource::<EntitySelection>().selected_entity;

        run_edit_scope(&mut world, "select", |world| {
            hierarchy_select(&mut world.resource_mut::<EntitySelection>(), first)
        });
        run_edit_scope(&mut world, "select", |world| {
            hierarchy_select(&mut world.resource_mut::<EntitySelection>(), second)
        });
        run_edit_scope(&mut world, "select", |world| {
            hierarchy_select(&mut world.resource_mut::<EntitySelection>(), second)
        });
        let undo_count_after_selecting = undo_count(&world);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let selected_after_undo = selected(&world);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(undo_count_after_selecting, 2);
        assert_eq!(selected_after_undo, Some(first));
        assert_eq!(selected(&world), Some(second));
    }

    #[test]
    fn a_component_added_or_removed_in_a_scope_leaves_and_comes_back() {
        let (mut world, mut assets) = scope_world();
        let entity = spawn_named(&mut world, "kept");

        run_edit_scope(&mut world, "remove name", |world| {
            world.remove_component::<Name>(entity)
        });
        let name_after_edit = name_of(&world, entity);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let name_after_undo = name_of(&world, entity);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(name_after_edit, None);
        assert_eq!(name_after_undo.as_deref(), Some("kept"));
        assert_eq!(name_of(&world, entity), None);
    }

    #[test]
    fn a_write_outside_a_scope_and_a_write_without_history_are_not_recorded() {
        let (mut world, _) = scope_world();
        let entity = spawn_named(&mut world, "before");

        rename(&mut world, entity, "outside");
        run_edit_scope(&mut world, "mirror", |world| {
            without_history(world, |world| rename(world, entity, "mirrored"))
        });

        assert_eq!(undo_count(&world), 0);
    }

    #[test]
    fn a_scope_that_borrows_every_component_mutably_records_only_the_changed_one() {
        let (mut world, mut assets) = scope_world();
        let changed = spawn_named(&mut world, "changed");
        let untouched = spawn_named(&mut world, "untouched");

        run_edit_scope(&mut world, "visit all", |world| {
            for (_, name) in world.iter_components_mut::<Name>() {
                name.0 = name.0.clone();
            }
        });
        let entries_after_unchanged_visit = undo_count(&world);
        run_edit_scope(&mut world, "change one", |world| {
            for (entity, name) in world.iter_components_mut::<Name>() {
                if entity == changed {
                    name.0 = "edited".to_string();
                }
            }
        });
        rename(&mut world, untouched, "written after the scope");
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        assert_eq!(entries_after_unchanged_visit, 0);
        assert_eq!(name_of(&world, changed).as_deref(), Some("changed"));
        assert_eq!(
            name_of(&world, untouched).as_deref(),
            Some("written after the scope")
        );
    }

    #[test]
    fn a_recorded_resource_is_undone_and_an_unrecorded_one_is_left() {
        let (mut world, mut assets) = scope_world();

        run_edit_scope(&mut world, "set", |world| {
            world.resource_mut::<ProbeSetting>().0 = 2;
            world.resource_mut::<ProbeSelection>().0 = 2;
        });
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let setting_after_undo = world.resource::<ProbeSetting>().0;
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(setting_after_undo, 1);
        assert_eq!(world.resource::<ProbeSetting>().0, 2);
        assert_eq!(world.resource::<ProbeSelection>().0, 2);
    }

    #[test]
    fn a_recorded_resource_added_or_removed_in_a_scope_leaves_and_comes_back() {
        #[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
        struct ProbeAddition(u32);

        let (mut world, mut assets) = scope_world();
        let added = |world: &World| world.get_resource::<ProbeAddition>().map(|probe| probe.0);
        let setting = |world: &World| world.get_resource::<ProbeSetting>().map(|probe| probe.0);

        run_edit_scope(&mut world, "add", |world| {
            world.insert_resource(ProbeAddition(7))
        });
        run_edit_scope(&mut world, "remove", |world| {
            world.remove_resource::<ProbeSetting>()
        });
        let setting_after_removal = setting(&world);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let setting_after_undo = setting(&world);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let added_after_undo = added(&world);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(setting_after_removal, None);
        assert_eq!(setting_after_undo, Some(1));
        assert_eq!(added_after_undo, None);
        assert_eq!(added(&world), Some(7));
        assert_eq!(setting(&world), None);
    }

    #[test]
    fn a_resource_taken_and_put_back_in_a_scope_leaves_no_entry() {
        let (mut world, _) = scope_world();

        run_edit_scope(&mut world, "take", |world| {
            let setting = world.remove_resource::<ProbeSetting>().expect("setting");
            world.insert_resource(setting);
        });

        assert_eq!(undo_count(&world), 0);
    }

    #[test]
    fn a_scope_that_writes_only_unrecorded_state_leaves_the_history_empty() {
        let (mut world, _) = scope_world();

        run_edit_scope(&mut world, "select", |world| {
            world.resource_mut::<ProbeSelection>().0 = 5;
        });

        assert_eq!(undo_count(&world), 0);
    }

    #[test]
    fn the_scopes_of_one_gesture_on_one_value_are_one_entry_holding_the_value_before_the_first() {
        let (mut world, mut assets) = scope_world();
        let entity = spawn_named(&mut world, "before the drag");
        world.resource_mut::<EditGesture>().is_continuing = true;

        for step_name in ["mid", "end"] {
            run_edit_scope(&mut world, "drag", |world| rename(world, entity, step_name));
        }
        let entries_of_the_drag = undo_count(&world);
        world.resource_mut::<EditGesture>().is_continuing = false;
        run_edit_scope(&mut world, "type", |world| rename(world, entity, "typed"));
        let entries_after_typing = undo_count(&world);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        assert_eq!(entries_of_the_drag, 1);
        assert_eq!(entries_after_typing, 2);
        assert_eq!(name_of(&world, entity).as_deref(), Some("before the drag"));
    }

    #[test]
    fn a_press_on_the_frame_after_a_release_starts_another_gesture() {
        let (mut world, _) = scope_world();
        world.insert_resource(MouseInput::default());
        let entity = spawn_named(&mut world, "before");
        let hold_pointer_for_a_frame = |world: &mut World, is_held: bool, name: &str| {
            world.resource_mut::<MouseInput>().left_pressed = is_held;
            advance_edit_gesture(world);
            run_edit_scope(world, "drag", |world| rename(world, entity, name));
        };

        hold_pointer_for_a_frame(&mut world, true, "first drag");
        hold_pointer_for_a_frame(&mut world, false, "first drag released");
        hold_pointer_for_a_frame(&mut world, true, "second drag");

        assert_eq!(undo_count(&world), 2);
    }

    #[test]
    fn a_clip_edited_and_a_clip_added_in_a_scope_are_undone_together() {
        let (mut world, mut assets) = scope_world();
        let edited_clip = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            "walk",
            EditableAnimationClip::new(0),
        );

        let added_clip = run_edit_scope(&mut world, "edit clips", |world| {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            clip_library.get_mut(edited_clip).expect("clip").duration = 2.0;
            clip_library_register_and_activate(
                &mut clip_library,
                &mut assets,
                "added",
                EditableAnimationClip::new(0),
            )
        });
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let duration_after_undo = world
            .resource::<ClipLibrary>()
            .get(edited_clip)
            .map(|clip| clip.duration);
        let is_added_clip_held_after_undo =
            world.resource::<ClipLibrary>().get(added_clip).is_some();
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        let clip_library = world.resource::<ClipLibrary>();
        assert_ne!(duration_after_undo, Some(2.0));
        assert!(!is_added_clip_held_after_undo);
        assert_eq!(clip_library.get(edited_clip).map(|c| c.duration), Some(2.0));
        assert!(clip_library.get(added_clip).is_some());
        assert_eq!(undo_count(&world), 1);
    }

    #[test]
    fn undo_and_redo_of_an_edit_show_the_clip_it_was_made_on_after_another_clip_was_shown() {
        let (mut world, mut assets) = scope_world();
        world.insert_resource(TimelineState::default());
        let register_clip = |world: &World, assets: &mut AssetStorage, name: &str| {
            clip_library_register_and_activate(
                &mut world.resource_mut::<ClipLibrary>(),
                assets,
                name,
                EditableAnimationClip::new(0),
            )
        };
        let edited_clip = register_clip(&world, &mut assets, "edited");
        let clip_shown_later = register_clip(&world, &mut assets, "shown later");
        let show = |world: &World, clip_id: SourceClipId| {
            world
                .resource_mut::<TimelineState>()
                .replace_shown_clip(Some(clip_id));
        };
        let shown = |world: &World| world.resource::<TimelineState>().current_clip_id;
        show(&world, edited_clip);

        run_edit_scope(&mut world, "edit clip", |world| {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            clip_library.get_mut(edited_clip).expect("clip").duration = 2.0;
        });
        show(&world, clip_shown_later);
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let shown_after_undo = shown(&world);
        show(&world, clip_shown_later);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert_eq!(shown_after_undo, Some(edited_clip));
        assert_eq!(shown(&world), Some(edited_clip));
    }

    fn roll_back(world: &mut World, assets: &mut AssetStorage) {
        let mut graphics = thyllore_vulkan_core::resource::GraphicsResources::default();
        roll_back_edit_scope(&mut SceneEdit::new(world, assets, &mut graphics))
            .expect("the scope is taken back");
    }

    #[test]
    fn a_scope_that_is_rolled_back_leaves_the_scene_and_the_history_as_it_found_them() {
        let (mut world, mut assets) = scope_world();
        let renamed = spawn_named(&mut world, "before");
        run_edit_scope(&mut world, "earlier edit", |world| {
            world.resource_mut::<ProbeSetting>().0 = 2;
        });

        open_edit_scope(&mut world);
        rename(&mut world, renamed, "written by the failed command");
        world.resource_mut::<ProbeSetting>().0 = 3;
        let spawned = spawn_named(&mut world, "spawned by the failed command");
        roll_back(&mut world, &mut assets);
        close_edit_scope(&mut world, "failed command");

        assert_eq!(name_of(&world, renamed).as_deref(), Some("before"));
        assert_eq!(world.resource::<ProbeSetting>().0, 2);
        assert!(!world.is_alive(spawned));
        assert_eq!(
            world.resource::<EditHistory>().undo_descriptions(),
            ["earlier edit"]
        );
    }

    #[test]
    fn an_entity_adopted_into_a_scope_leaves_with_its_undo_and_none_of_its_writes_is_an_entry() {
        let (mut world, mut assets) = scope_world();
        let adopted = without_history(&mut world, |world| spawn_named(world, "added"));

        run_edit_scope(&mut world, "add", |world| {
            world.adopt_into_edit_scope(adopted);
            rename(world, adopted, "loaded");
        });
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);
        let is_alive_after_undo = world.is_alive(adopted);
        apply_history(&mut world, &mut assets, HistoryCommand::Redo);

        assert!(!is_alive_after_undo);
        assert_eq!(name_of(&world, adopted).as_deref(), Some("loaded"));
        assert_eq!(undo_count(&world), 1);
    }

    #[test]
    fn what_an_entry_holds_of_an_entity_is_not_recorded_a_second_time() {
        let (mut world, _) = scope_world();
        let owner = spawn_named(&mut world, "owner");

        run_edit_scope(&mut world, "replace contents", |world| {
            world.hold_contents_in_entry(owner, vec![TypeId::of::<Name>()]);
            rename(world, owner, "held by the entry");
            let child = world.spawn();
            world.insert_component(child, Parent(owner));
        });

        assert_eq!(undo_count(&world), 0);
    }

    #[test]
    fn a_clip_rebound_in_a_scope_is_undone_to_the_clip_before() {
        let (mut world, mut assets) = scope_world();
        let clip_id = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            "user",
            EditableAnimationClip::new(0),
        );
        let duration_before = world
            .resource::<ClipLibrary>()
            .get(clip_id)
            .map(|c| c.duration);

        run_edit_scope(&mut world, "load", |world| {
            let mut clip_library = world.resource_mut::<ClipLibrary>();
            clip_library.rebind_mut(clip_id).expect("clip").duration = 9.0;
        });
        apply_history(&mut world, &mut assets, HistoryCommand::Undo);

        assert_eq!(
            world
                .resource::<ClipLibrary>()
                .get(clip_id)
                .map(|c| c.duration),
            duration_before
        );
    }

    #[test]
    fn a_clip_read_through_a_mutable_borrow_and_left_unchanged_is_not_recorded() {
        let (mut world, mut assets) = scope_world();
        let clip_id = clip_library_register_and_activate(
            &mut world.resource_mut::<ClipLibrary>(),
            &mut assets,
            "walk",
            EditableAnimationClip::new(0),
        );
        world.resource_mut::<ClipLibrary>().get_mut(clip_id);

        run_edit_scope(&mut world, "touch", |world| {
            world.resource_mut::<ClipLibrary>().get_mut(clip_id);
        });

        assert_eq!(undo_count(&world), 0);
    }
}
