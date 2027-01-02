//! Turns a bound `ToolCall` into either a `HelmCommand` or a report.
//!
//! The dispatcher never mutates the world. Edits go out as `HelmCommand`s so the
//! existing undo/redo and event dispatch phase keep working unchanged, and no
//! second mutation path is created.

use crate::ecs::component::{EditorDisplay, EntityIcon};
use crate::ecs::resource::{EntitySelection, TimelineState};
use crate::ecs::systems::helm::HelmCommand;
use crate::ecs::systems::model_load_systems::collect_entity_trees;
use crate::ecs::systems::role_chain_requests;
use crate::ecs::world::{Entity, World};
use crate::helm::components::tool_call::{
    ComposeRequest, FocusTarget, MotionCategory, ObjectName, ShotPreset, SpeedPreset, SpringTarget,
    ToolCall, VisibilityState,
};
use crate::helm::systems::seek::{resolve_seek_time, TimelineContext};
use crate::scene::find_scene_owner_entities;

use super::name_resolver::{
    list_entity_names, read_entity_name, resolve_entity_by_name, resolve_entity_by_whole_name,
    resolve_entity_by_whole_name_among, NameResolution,
};

#[derive(Clone, Debug, PartialEq)]
pub enum DispatchOutcome {
    Command(HelmCommand),
    Report(String),
    MotionRequest {
        category: MotionCategory,
        speed: SpeedPreset,
    },
    CameraDirectionRequest {
        utterance: String,
        target: Option<Entity>,
    },
    Rejected(DispatchError),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DispatchError {
    ObjectNotFound(String),
    ObjectNameAmbiguous {
        requested: String,
        candidates: Vec<String>,
    },
    NothingSelected,
    NoSpringTarget(SpringTarget),
    ObjectNotHeldByScene(String),
    ObjectChangedSinceConfirmation(String),
}

pub fn dispatch_tool_call(
    world: &World,
    timeline: &TimelineContext,
    call: &ToolCall,
) -> DispatchOutcome {
    match call {
        ToolCall::ListObjects => report_object_list(world),
        ToolCall::DescribeSelection => report_selection(world),
        ToolCall::GetPlaybackState => report_playback_state(world),
        ToolCall::TakeScreenshot => DispatchOutcome::Command(HelmCommand::TakeScreenshot),

        ToolCall::PlayAnimation => DispatchOutcome::Command(HelmCommand::Play),
        ToolCall::PauseAnimation => DispatchOutcome::Command(HelmCommand::Pause),
        ToolCall::StopAnimation => DispatchOutcome::Command(HelmCommand::Stop),
        ToolCall::ToggleLoop => DispatchOutcome::Command(HelmCommand::ToggleLoop),

        ToolCall::SetPlaybackSpeed(preset) => {
            DispatchOutcome::Command(HelmCommand::SetSpeed(preset.to_multiplier()))
        }
        ToolCall::SeekTime(position) => {
            DispatchOutcome::Command(HelmCommand::SetTime(resolve_seek_time(timeline, *position)))
        }

        ToolCall::SelectObject(name) => {
            dispatch_for_named_object(world, name, |entity| HelmCommand::SelectEntity(entity))
        }
        ToolCall::SetObjectVisibility(name, state) => {
            dispatch_visibility_change(world, name, *state)
        }

        ToolCall::DeleteObject(name) => dispatch_scene_held_removal(world, name),

        ToolCall::FocusCamera(target) => dispatch_camera_focus(world, *target),

        ToolCall::Undo => DispatchOutcome::Command(HelmCommand::Undo),
        ToolCall::Redo => DispatchOutcome::Command(HelmCommand::Redo),
        ToolCall::SaveScene => DispatchOutcome::Command(HelmCommand::SaveScene),

        ToolCall::GenerateMotion(category, speed) => DispatchOutcome::MotionRequest {
            category: *category,
            speed: *speed,
        },
        ToolCall::ComposeMotion(request) => dispatch_compose_motion(world, timeline, *request),

        ToolCall::CameraShot(preset, speed) => dispatch_camera_shot(world, *preset, *speed),

        ToolCall::CameraDirection(name) => dispatch_camera_direction(world, name),

        ToolCall::GenerateSprings(target) => dispatch_generate_springs(world, *target),
    }
}

fn dispatch_for_named_object(
    world: &World,
    name: &ObjectName,
    to_command: impl Fn(Entity) -> HelmCommand,
) -> DispatchOutcome {
    let resolution = resolve_entity_by_name(world, name.as_str());
    dispatch_resolved_object(world, name, resolution, to_command)
}

fn dispatch_resolved_object(
    world: &World,
    name: &ObjectName,
    resolution: NameResolution,
    to_command: impl Fn(Entity) -> HelmCommand,
) -> DispatchOutcome {
    match resolution {
        NameResolution::Resolved(entity) => DispatchOutcome::Command(to_command(entity)),
        NameResolution::NotFound => {
            DispatchOutcome::Rejected(DispatchError::ObjectNotFound(name.0.clone()))
        }
        NameResolution::Ambiguous(entities) => {
            DispatchOutcome::Rejected(DispatchError::ObjectNameAmbiguous {
                requested: name.0.clone(),
                candidates: entities
                    .iter()
                    .filter_map(|entity| read_entity_name(world, *entity))
                    .collect(),
            })
        }
    }
}

fn dispatch_visibility_change(
    world: &World,
    name: &ObjectName,
    state: VisibilityState,
) -> DispatchOutcome {
    let visibility = state.to_visibility();
    dispatch_for_named_object(world, name, move |entity| {
        HelmCommand::SetEntityVisible(entity, visibility)
    })
}

/// The entity `call` removes from the scene as it is now; `None` for a call that removes none.
pub fn find_removal_target(world: &World, call: &ToolCall) -> Option<Entity> {
    let ToolCall::DeleteObject(name) = call else {
        return None;
    };

    match resolve_scene_held_entity(world, name) {
        NameResolution::Resolved(entity) => Some(entity),
        NameResolution::NotFound | NameResolution::Ambiguous(_) => None,
    }
}

/// What a removal of one entity takes with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemovalExtent {
    pub icon: Option<EntityIcon>,
    pub descendant_count: usize,
}

pub fn read_removal_extent(world: &World, target: Entity) -> RemovalExtent {
    let leaving_entities = collect_entity_trees(world, &[target]);

    RemovalExtent {
        icon: world
            .get_component::<EditorDisplay>(target)
            .map(|display| display.icon),
        descendant_count: leaving_entities.len().saturating_sub(1),
    }
}

/// Dispatches a call the user confirmed while it would remove `confirmed_removal_target`; a
/// removal whose name means another entity by now is rejected.
pub fn dispatch_confirmed_tool_call(
    world: &World,
    timeline: &TimelineContext,
    call: &ToolCall,
    confirmed_removal_target: Option<Entity>,
) -> DispatchOutcome {
    if let ToolCall::DeleteObject(name) = call {
        if find_removal_target(world, call) != confirmed_removal_target {
            return DispatchOutcome::Rejected(DispatchError::ObjectChangedSinceConfirmation(
                name.0.clone(),
            ));
        }
    }

    dispatch_tool_call(world, timeline, call)
}

fn resolve_scene_held_entity(world: &World, name: &ObjectName) -> NameResolution {
    let scene_owners = find_scene_owner_entities(world);

    resolve_entity_by_whole_name_among(world, name.as_str(), &scene_owners)
}

/// Only an entity the scene holds can be removed, and only the one whose whole name was confirmed.
fn dispatch_scene_held_removal(world: &World, name: &ObjectName) -> DispatchOutcome {
    let resolution = resolve_scene_held_entity(world, name);

    let names_unheld_entity = resolution == NameResolution::NotFound
        && resolve_entity_by_whole_name(world, name.as_str()) != NameResolution::NotFound;
    if names_unheld_entity {
        return DispatchOutcome::Rejected(DispatchError::ObjectNotHeldByScene(name.0.clone()));
    }

    dispatch_resolved_object(world, name, resolution, HelmCommand::RemoveSceneHeldEntity)
}

fn dispatch_compose_motion(
    world: &World,
    timeline: &TimelineContext,
    request: ComposeRequest,
) -> DispatchOutcome {
    let target = read_selected_entity(world).or_else(|| {
        world
            .get_resource::<TimelineState>()
            .and_then(|state| state.target_entity)
    });
    match target {
        Some(entity) => DispatchOutcome::Command(HelmCommand::ComposeMotion {
            entity,
            spec: request.to_motion_spec(),
            start_time: timeline.current_time,
        }),
        None => DispatchOutcome::Rejected(DispatchError::NothingSelected),
    }
}

fn dispatch_camera_focus(world: &World, target: FocusTarget) -> DispatchOutcome {
    match target {
        FocusTarget::Model => DispatchOutcome::Command(HelmCommand::MoveCameraToModel),
        FocusTarget::Reset => DispatchOutcome::Command(HelmCommand::ResetCamera),
        FocusTarget::Selection => match read_selected_entity(world) {
            Some(entity) => DispatchOutcome::Command(HelmCommand::FocusOnEntity(entity)),
            None => DispatchOutcome::Rejected(DispatchError::NothingSelected),
        },
    }
}

fn dispatch_camera_shot(world: &World, preset: ShotPreset, speed: SpeedPreset) -> DispatchOutcome {
    match preset {
        ShotPreset::LookAtSelection | ShotPreset::OrbitAroundSelection => {
            match read_selected_entity(world) {
                Some(entity) => DispatchOutcome::Command(HelmCommand::CameraShot {
                    preset,
                    speed,
                    target: Some(entity),
                }),
                None => DispatchOutcome::Rejected(DispatchError::NothingSelected),
            }
        }
        ShotPreset::DollyIn
        | ShotPreset::DollyOut
        | ShotPreset::CraneUp
        | ShotPreset::CraneDown => DispatchOutcome::Command(HelmCommand::CameraShot {
            preset,
            speed,
            target: None,
        }),
    }
}

fn dispatch_camera_direction(world: &World, utterance: &str) -> DispatchOutcome {
    let target = match resolve_entity_by_name(world, utterance) {
        NameResolution::Resolved(entity) => Some(entity),
        NameResolution::NotFound => read_selected_entity(world),
        NameResolution::Ambiguous(entities) => {
            read_selected_entity(world).or_else(|| entities.first().copied())
        }
    };
    DispatchOutcome::CameraDirectionRequest {
        utterance: utterance.to_string(),
        target,
    }
}

fn dispatch_generate_springs(world: &World, target: SpringTarget) -> DispatchOutcome {
    if role_chain_requests(world, target.submesh_role()).is_empty() {
        return DispatchOutcome::Rejected(DispatchError::NoSpringTarget(target));
    }
    DispatchOutcome::Command(HelmCommand::GenerateSprings(target))
}

fn read_selected_entity(world: &World) -> Option<Entity> {
    world
        .get_resource::<EntitySelection>()
        .and_then(|state| state.selected_entity)
}

fn report_object_list(world: &World) -> DispatchOutcome {
    let names = list_entity_names(world);
    if names.is_empty() {
        return DispatchOutcome::Report("The scene has no named objects.".to_string());
    }
    DispatchOutcome::Report(format!("{} objects: {}", names.len(), names.join(", ")))
}

fn report_selection(world: &World) -> DispatchOutcome {
    let Some(entity) = read_selected_entity(world) else {
        return DispatchOutcome::Rejected(DispatchError::NothingSelected);
    };

    let label = read_entity_name(world, entity).unwrap_or_else(|| format!("entity {}", entity));
    DispatchOutcome::Report(format!("Selected: {}", label))
}

fn report_playback_state(world: &World) -> DispatchOutcome {
    let Some(timeline) = world.get_resource::<TimelineState>() else {
        return DispatchOutcome::Report("No timeline is active.".to_string());
    };

    let motion = if timeline.playing {
        "playing"
    } else {
        "paused"
    };
    let looping = if timeline.looping { "on" } else { "off" };
    DispatchOutcome::Report(format!(
        "{} at {:.2}s, speed {:.2}x, loop {}",
        motion, timeline.current_time, timeline.speed, looping
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::world::{Name, Visibility};
    use crate::helm::components::tool_call::SeekPosition;

    fn spawn_named(world: &mut World, name: &str) -> Entity {
        let entity = world.spawn();
        world.insert_component(entity, Name(name.to_string()));
        entity
    }

    fn select(world: &mut World, entity: Entity) {
        let mut state = EntitySelection::default();
        state.selected_entity = Some(entity);
        world.insert_resource(state);
    }

    fn empty_timeline() -> TimelineContext {
        TimelineContext::default()
    }

    fn dispatch(world: &World, call: ToolCall) -> DispatchOutcome {
        dispatch_tool_call(world, &empty_timeline(), &call)
    }

    fn expect_command(outcome: DispatchOutcome) -> HelmCommand {
        match outcome {
            DispatchOutcome::Command(command) => command,
            other => panic!("expected a command, got {:?}", other),
        }
    }

    fn expect_report(outcome: DispatchOutcome) -> String {
        match outcome {
            DispatchOutcome::Report(text) => text,
            other => panic!("expected a report, got {:?}", other),
        }
    }

    fn expect_rejection(outcome: DispatchOutcome) -> DispatchError {
        match outcome {
            DispatchOutcome::Rejected(error) => error,
            other => panic!("expected a rejection, got {:?}", other),
        }
    }

    #[test]
    fn generating_springs_without_a_submesh_of_the_role_is_rejected() {
        let world = World::new();
        assert_eq!(
            expect_rejection(dispatch(
                &world,
                ToolCall::GenerateSprings(SpringTarget::Hair)
            )),
            DispatchError::NoSpringTarget(SpringTarget::Hair)
        );
    }

    #[test]
    fn playback_tools_map_to_their_timeline_events() {
        let world = World::new();
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::PlayAnimation)),
            HelmCommand::Play
        ));
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::PauseAnimation)),
            HelmCommand::Pause
        ));
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::StopAnimation)),
            HelmCommand::Stop
        ));
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::ToggleLoop)),
            HelmCommand::ToggleLoop
        ));
    }

    #[test]
    fn edit_history_tools_map_to_their_events() {
        let world = World::new();
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::Undo)),
            HelmCommand::Undo
        ));
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::Redo)),
            HelmCommand::Redo
        ));
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::SaveScene)),
            HelmCommand::SaveScene
        ));
    }

    #[test]
    fn speed_presets_reach_the_event_as_multipliers() {
        let world = World::new();
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::SetPlaybackSpeed(SpeedPreset::Slow))),
            HelmCommand::SetSpeed(multiplier) if multiplier == 0.5
        ));
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::SetPlaybackSpeed(SpeedPreset::Fast))),
            HelmCommand::SetSpeed(multiplier) if multiplier == 2.0
        ));
    }

    #[test]
    fn seek_uses_the_supplied_timeline_context() {
        let world = World::new();
        let timeline = TimelineContext {
            current_time: 1.0,
            duration: 6.0,
            keyframe_times: vec![0.0, 3.0],
        };

        let to_end = dispatch_tool_call(&world, &timeline, &ToolCall::SeekTime(SeekPosition::End));
        assert!(matches!(
            expect_command(to_end),
            HelmCommand::SetTime(time) if time == 6.0
        ));

        let to_next = dispatch_tool_call(
            &world,
            &timeline,
            &ToolCall::SeekTime(SeekPosition::NextKey),
        );
        assert!(matches!(
            expect_command(to_next),
            HelmCommand::SetTime(time) if time == 3.0
        ));
    }

    #[test]
    fn selecting_a_known_object_resolves_to_its_entity() {
        let mut world = World::new();
        let hero = spawn_named(&mut world, "Hero");

        let outcome = dispatch(&world, ToolCall::SelectObject(ObjectName("Hero".into())));
        assert!(matches!(
            expect_command(outcome),
            HelmCommand::SelectEntity(entity) if entity == hero
        ));
    }

    #[test]
    fn selecting_an_unknown_object_is_rejected_before_any_event() {
        let mut world = World::new();
        spawn_named(&mut world, "Hero");

        let outcome = dispatch(&world, ToolCall::SelectObject(ObjectName("Dragon".into())));
        assert_eq!(
            expect_rejection(outcome),
            DispatchError::ObjectNotFound("Dragon".into())
        );
    }

    #[test]
    fn an_ambiguous_name_is_rejected_with_the_candidate_names() {
        let mut world = World::new();
        spawn_named(&mut world, "Light01");
        spawn_named(&mut world, "Light02");

        let outcome = dispatch(&world, ToolCall::SelectObject(ObjectName("light".into())));
        assert_eq!(
            expect_rejection(outcome),
            DispatchError::ObjectNameAmbiguous {
                requested: "light".into(),
                candidates: vec!["Light01".into(), "Light02".into()],
            }
        );
    }

    #[test]
    fn hiding_an_object_carries_the_visibility_state() {
        let mut world = World::new();
        let floor = spawn_named(&mut world, "Floor");

        let outcome = dispatch(
            &world,
            ToolCall::SetObjectVisibility(ObjectName("Floor".into()), VisibilityState::Hide),
        );
        assert!(matches!(
            expect_command(outcome),
            HelmCommand::SetEntityVisible(entity, Visibility::Hidden) if entity == floor
        ));
    }

    #[test]
    fn deleting_an_object_the_scene_holds_removes_that_entity() {
        let mut world = crate::scene::world_with_scene_hooks();
        let probe = crate::hooks::scene::spawn_scene_owner(
            &mut world,
            "Probe",
            crate::scene::test_support::ProbeOwner {
                position: [0.0, 0.0, 0.0],
                level: 1.0,
            },
        );

        let outcome = dispatch(&world, ToolCall::DeleteObject(ObjectName("Probe".into())));
        assert!(matches!(
            expect_command(outcome),
            HelmCommand::RemoveSceneHeldEntity(entity) if entity == probe
        ));
    }

    #[test]
    fn the_extent_of_a_removal_counts_every_entity_under_its_target() {
        let mut world = World::new();
        let model = spawn_named(&mut world, "Hero");
        world.insert_component(model, EditorDisplay::new(EntityIcon::Model));
        let mesh = spawn_named(&mut world, "Hero Sword");
        let blade = spawn_named(&mut world, "Blade");
        world.add_child(model, mesh);
        world.add_child(mesh, blade);

        assert_eq!(
            read_removal_extent(&world, model),
            RemovalExtent {
                icon: Some(EntityIcon::Model),
                descendant_count: 2,
            }
        );
        assert_eq!(
            read_removal_extent(&world, blade),
            RemovalExtent {
                icon: None,
                descendant_count: 0,
            }
        );
    }

    #[test]
    fn deleting_resolves_the_name_among_the_entities_the_scene_holds() {
        let mut world = crate::scene::world_with_scene_hooks();
        let hero = crate::hooks::scene::spawn_scene_owner(
            &mut world,
            "Hero",
            crate::scene::test_support::ProbeOwner::default(),
        );
        spawn_named(&mut world, "Hero");

        let outcome = dispatch(&world, ToolCall::DeleteObject(ObjectName("hero".into())));
        assert!(matches!(
            expect_command(outcome),
            HelmCommand::RemoveSceneHeldEntity(entity) if entity == hero
        ));
    }

    #[test]
    fn a_confirmed_removal_takes_the_entity_the_confirmation_was_asked_for() {
        let mut world = crate::scene::world_with_scene_hooks();
        let hero = crate::hooks::scene::spawn_scene_owner(
            &mut world,
            "Hero",
            crate::scene::test_support::ProbeOwner::default(),
        );
        let call = ToolCall::DeleteObject(ObjectName("Hero".into()));
        let confirmed_target = find_removal_target(&world, &call);

        let outcome =
            dispatch_confirmed_tool_call(&world, &empty_timeline(), &call, confirmed_target);

        assert!(matches!(
            expect_command(outcome),
            HelmCommand::RemoveSceneHeldEntity(entity) if entity == hero
        ));
    }

    #[test]
    fn a_confirmed_removal_never_takes_another_entity_that_got_the_name_since() {
        let mut world = crate::scene::world_with_scene_hooks();
        let confirmed_entity = crate::hooks::scene::spawn_scene_owner(
            &mut world,
            "Hero",
            crate::scene::test_support::ProbeOwner::default(),
        );
        let call = ToolCall::DeleteObject(ObjectName("Hero".into()));
        let confirmed_target = find_removal_target(&world, &call);
        world.insert_component(confirmed_entity, Name("Villain".to_string()));
        crate::hooks::scene::spawn_scene_owner(
            &mut world,
            "Hero",
            crate::scene::test_support::ProbeOwner::default(),
        );

        let outcome =
            dispatch_confirmed_tool_call(&world, &empty_timeline(), &call, confirmed_target);

        assert_eq!(
            expect_rejection(outcome),
            DispatchError::ObjectChangedSinceConfirmation("Hero".into())
        );
    }

    #[test]
    fn deleting_an_object_the_scene_does_not_hold_is_rejected() {
        let mut world = crate::scene::world_with_scene_hooks();
        spawn_named(&mut world, "Hero Sword");

        let outcome = dispatch(
            &world,
            ToolCall::DeleteObject(ObjectName("Hero Sword".into())),
        );
        assert_eq!(
            expect_rejection(outcome),
            DispatchError::ObjectNotHeldByScene("Hero Sword".into())
        );
    }

    #[test]
    fn showing_an_object_carries_the_visibility_state() {
        let mut world = World::new();
        let floor = spawn_named(&mut world, "Floor");

        let outcome = dispatch(
            &world,
            ToolCall::SetObjectVisibility(ObjectName("Floor".into()), VisibilityState::Show),
        );
        assert!(matches!(
            expect_command(outcome),
            HelmCommand::SetEntityVisible(entity, Visibility::Shown) if entity == floor
        ));
    }

    #[test]
    fn focusing_the_model_and_resetting_need_no_selection() {
        let world = World::new();
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::FocusCamera(FocusTarget::Model))),
            HelmCommand::MoveCameraToModel
        ));
        assert!(matches!(
            expect_command(dispatch(&world, ToolCall::FocusCamera(FocusTarget::Reset))),
            HelmCommand::ResetCamera
        ));
    }

    #[test]
    fn focusing_the_selection_requires_a_selection() {
        let world = World::new();
        let outcome = dispatch(&world, ToolCall::FocusCamera(FocusTarget::Selection));
        assert_eq!(expect_rejection(outcome), DispatchError::NothingSelected);
    }

    #[test]
    fn focusing_the_selection_uses_the_selected_entity() {
        let mut world = World::new();
        let hero = spawn_named(&mut world, "Hero");
        select(&mut world, hero);

        let outcome = dispatch(&world, ToolCall::FocusCamera(FocusTarget::Selection));
        assert!(matches!(
            expect_command(outcome),
            HelmCommand::FocusOnEntity(entity) if entity == hero
        ));
    }

    #[test]
    fn listing_objects_reports_every_name() {
        let mut world = World::new();
        spawn_named(&mut world, "Hero");
        spawn_named(&mut world, "Camera01");

        assert_eq!(
            expect_report(dispatch(&world, ToolCall::ListObjects)),
            "2 objects: Camera01, Hero"
        );
    }

    #[test]
    fn listing_objects_in_an_empty_scene_reports_rather_than_fails() {
        let world = World::new();
        assert_eq!(
            expect_report(dispatch(&world, ToolCall::ListObjects)),
            "The scene has no named objects."
        );
    }

    #[test]
    fn describing_the_selection_requires_a_selection() {
        let world = World::new();
        let outcome = dispatch(&world, ToolCall::DescribeSelection);
        assert_eq!(expect_rejection(outcome), DispatchError::NothingSelected);
    }

    #[test]
    fn describing_the_selection_names_the_selected_entity() {
        let mut world = World::new();
        let hero = spawn_named(&mut world, "Hero");
        select(&mut world, hero);

        assert_eq!(
            expect_report(dispatch(&world, ToolCall::DescribeSelection)),
            "Selected: Hero"
        );
    }

    #[test]
    fn playback_state_reports_the_timeline_resource() {
        let mut world = World::new();
        let mut timeline = TimelineState::new();
        timeline.playing = true;
        timeline.current_time = 1.5;
        timeline.speed = 2.0;
        timeline.looping = false;
        world.insert_resource(timeline);

        assert_eq!(
            expect_report(dispatch(&world, ToolCall::GetPlaybackState)),
            "playing at 1.50s, speed 2.00x, loop off"
        );
    }

    #[test]
    fn playback_state_without_a_timeline_reports_rather_than_panics() {
        let world = World::new();
        assert_eq!(
            expect_report(dispatch(&world, ToolCall::GetPlaybackState)),
            "No timeline is active."
        );
    }

    #[test]
    fn motion_generation_is_deferred_to_curve_copilot() {
        let world = World::new();
        let outcome = dispatch(
            &world,
            ToolCall::GenerateMotion(MotionCategory::Walk, SpeedPreset::Slow),
        );
        assert!(matches!(
            outcome,
            DispatchOutcome::MotionRequest {
                category: MotionCategory::Walk,
                speed: SpeedPreset::Slow,
            }
        ));
    }

    #[test]
    fn compose_motion_targets_the_selection_at_the_playhead() {
        use thyllore_avatar_core::motion::seed::MotionSide;

        let mut world = World::new();
        let hero = spawn_named(&mut world, "Hero");
        select(&mut world, hero);
        let timeline = TimelineContext {
            current_time: 1.25,
            ..empty_timeline()
        };

        let request = ComposeRequest {
            motion: "wave",
            side: MotionSide::Left,
            count: 2,
            speed: SpeedPreset::Normal,
        };
        let outcome = dispatch_tool_call(&world, &timeline, &ToolCall::ComposeMotion(request));
        match expect_command(outcome) {
            HelmCommand::ComposeMotion {
                entity,
                spec,
                start_time,
            } => {
                assert_eq!(entity, hero);
                assert_eq!(spec, request.to_motion_spec());
                assert_eq!(start_time, 1.25);
            }
            other => panic!("expected ComposeMotion, got {other:?}"),
        }
    }

    #[test]
    fn compose_motion_without_a_target_is_rejected() {
        use thyllore_avatar_core::motion::seed::MotionSide;

        let world = World::new();
        let outcome = dispatch(
            &world,
            ToolCall::ComposeMotion(ComposeRequest {
                motion: "wave",
                side: MotionSide::Right,
                count: 1,
                speed: SpeedPreset::Normal,
            }),
        );
        assert_eq!(expect_rejection(outcome), DispatchError::NothingSelected);
    }

    #[test]
    fn a_rejected_call_never_produces_a_command() {
        let world = World::new();
        let outcome = dispatch(&world, ToolCall::SelectObject(ObjectName("Ghost".into())));
        assert!(matches!(outcome, DispatchOutcome::Rejected(_)));
    }

    #[test]
    fn camera_shot_dolly_in_without_selection_has_no_target() {
        let world = World::new();
        let outcome = dispatch(
            &world,
            ToolCall::CameraShot(ShotPreset::DollyIn, SpeedPreset::Fast),
        );
        assert!(matches!(
            outcome,
            DispatchOutcome::Command(HelmCommand::CameraShot {
                preset: ShotPreset::DollyIn,
                speed: SpeedPreset::Fast,
                target: None,
            })
        ));
    }

    #[test]
    fn camera_shot_look_at_selection_without_selection_is_rejected() {
        let world = World::new();
        let outcome = dispatch(
            &world,
            ToolCall::CameraShot(ShotPreset::LookAtSelection, SpeedPreset::Normal),
        );
        assert_eq!(expect_rejection(outcome), DispatchError::NothingSelected);
    }

    #[test]
    fn camera_shot_look_at_selection_with_selection_has_target() {
        let mut world = World::new();
        let hero = spawn_named(&mut world, "Hero");
        select(&mut world, hero);

        let outcome = dispatch(
            &world,
            ToolCall::CameraShot(ShotPreset::LookAtSelection, SpeedPreset::Normal),
        );
        assert!(matches!(
            expect_command(outcome),
            HelmCommand::CameraShot {
                preset: ShotPreset::LookAtSelection,
                speed: SpeedPreset::Normal,
                target: Some(e)
            } if e == hero
        ));
    }

    #[test]
    fn deleting_never_takes_a_scene_held_entity_whose_name_only_contains_the_requested_one() {
        let mut world = crate::scene::world_with_scene_hooks();
        spawn_named(&mut world, "Hero");
        crate::hooks::scene::spawn_scene_owner(
            &mut world,
            "Heroine",
            crate::scene::test_support::ProbeOwner::default(),
        );

        let outcome = dispatch(&world, ToolCall::DeleteObject(ObjectName("Hero".into())));
        assert_eq!(
            expect_rejection(outcome),
            DispatchError::ObjectNotHeldByScene("Hero".into())
        );
    }
}
