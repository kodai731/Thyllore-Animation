use crate::ecs::resource::{ClipLibrary, SimulationWriteReport};
use crate::ecs::systems::{build_clip_entry, record_entry};
use crate::ecs::world::World;
use thyllore_anim_core::editable::SourceClip;

/// Whether the recorded values a simulation phase writes are being captured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimulationWriteWatch {
    Watching,
    Off,
}

/// Off outside debug builds and in a world that reports no simulation writes, so the check costs nothing there.
pub fn watch_simulation_writes(world: &mut World) -> SimulationWriteWatch {
    if !cfg!(debug_assertions) || !world.contains_resource::<SimulationWriteReport>() {
        return SimulationWriteWatch::Off;
    }

    world.open_edit_journal();
    if let Some(mut clip_library) = world.get_resource_mut::<ClipLibrary>() {
        clip_library.open_journal();
    }
    SimulationWriteWatch::Watching
}

/// Warns once for each recorded type a simulation phase changed: such a write is an edit the history
/// does not record.
pub fn report_simulation_writes(
    world: &mut World,
    phase_name: &'static str,
    watch: SimulationWriteWatch,
) {
    if watch == SimulationWriteWatch::Off {
        return;
    }
    let Some(journal) = world.close_edit_journal() else {
        return;
    };

    let writes = journal.close_unrecorded(world);
    let mut changed_types = writes.changed_types;
    if !find_changed_clips(world).is_empty() {
        changed_types.push(std::any::type_name::<SourceClip>());
    }

    for entry in writes.noted_entries {
        record_entry(world, entry);
    }
    warn_once_for_each(world, phase_name, &changed_types);
}

fn find_changed_clips(world: &World) -> Vec<thyllore_anim_core::editable::SourceClipId> {
    let clips_before = world
        .get_resource_mut::<ClipLibrary>()
        .map(|mut clip_library| clip_library.close_journal())
        .unwrap_or_default();

    clips_before
        .into_iter()
        .filter_map(|(clip_id, clip_before)| {
            build_clip_entry(world, clip_id, clip_before, "").map(|_| clip_id)
        })
        .collect()
}

fn warn_once_for_each(world: &World, phase_name: &'static str, changed_types: &[&'static str]) {
    let mut report = world.resource_mut::<SimulationWriteReport>();

    for type_name in changed_types {
        if report.reported.insert((phase_name, type_name)) {
            log_warn!(
                "Phase {} changed the recorded {} outside an edit; undo does not restore it",
                phase_name,
                type_name
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::world::Name;

    #[derive(Clone, Debug, PartialEq, thyllore_history_core::Recorded)]
    struct ProbeSetting(u32);

    #[derive(Clone, Debug, PartialEq, thyllore_history_core::Unrecorded)]
    #[unrecorded(view)]
    struct ProbeView(u32);

    fn watched_world() -> World {
        let mut world = World::new();
        world.insert_resource(SimulationWriteReport::default());
        world.insert_resource(ProbeSetting(1));
        world.insert_resource(ProbeView(1));
        world
    }

    fn reported_count(world: &World) -> usize {
        world.resource::<SimulationWriteReport>().reported.len()
    }

    #[test]
    fn a_recorded_resource_and_a_recorded_component_a_phase_changed_are_reported() {
        let mut world = watched_world();
        let entity = world.spawn();
        world.insert_component(entity, Name("before".to_string()));

        let watch = watch_simulation_writes(&mut world);
        world.resource_mut::<ProbeSetting>().0 = 2;
        world.get_component_mut::<Name>(entity).expect("name").0 = "after".to_string();
        report_simulation_writes(&mut world, "timeline", watch);

        assert_eq!(reported_count(&world), 2);
    }

    #[test]
    fn an_unrecorded_write_and_a_recorded_value_left_as_it_was_are_not_reported() {
        let mut world = watched_world();

        let watch = watch_simulation_writes(&mut world);
        world.resource_mut::<ProbeView>().0 = 2;
        world.resource_mut::<ProbeSetting>().0 = 1;
        report_simulation_writes(&mut world, "timeline", watch);

        assert_eq!(reported_count(&world), 0);
    }

    #[test]
    fn a_write_made_without_history_is_not_reported() {
        let mut world = watched_world();

        let watch = watch_simulation_writes(&mut world);
        crate::ecs::systems::without_history(&mut world, |world| {
            world.resource_mut::<ProbeSetting>().0 = 2;
        });
        report_simulation_writes(&mut world, "animation", watch);

        assert_eq!(reported_count(&world), 0);
    }

    #[test]
    fn a_simulation_write_is_reported_once_for_its_phase() {
        let mut world = watched_world();

        for (phase_name, value) in [("timeline", 2), ("timeline", 3), ("view", 4)] {
            let watch = watch_simulation_writes(&mut world);
            world.resource_mut::<ProbeSetting>().0 = value;
            report_simulation_writes(&mut world, phase_name, watch);
        }

        assert_eq!(reported_count(&world), 2);
    }

    #[test]
    fn a_world_that_reports_no_simulation_writes_is_not_watched() {
        let mut world = World::new();

        assert_eq!(
            watch_simulation_writes(&mut world),
            SimulationWriteWatch::Off
        );
    }
}
