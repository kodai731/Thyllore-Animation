use crate::ecs::resource::SimulationWriteReport;
use crate::ecs::world::World;
use crate::hooks::scene::SceneValue;
use crate::hooks::scene_resource::SceneResourceHooks;

/// The saved form of every scene resource at one moment of a frame.
#[derive(Default)]
pub struct SavedResourceSnapshot {
    values: Vec<(&'static str, Option<SceneValue>)>,
}

/// Empty outside debug builds and in a world that reports no simulation writes, so the check costs nothing there.
pub fn capture_saved_resources(world: &World) -> SavedResourceSnapshot {
    if !cfg!(debug_assertions) || !world.contains_resource::<SimulationWriteReport>() {
        return SavedResourceSnapshot::default();
    }
    let Some(hooks) = world.get_resource::<SceneResourceHooks>() else {
        return SavedResourceSnapshot::default();
    };

    SavedResourceSnapshot {
        values: hooks
            .iter()
            .map(|hook| (hook.type_key, (hook.capture)(world)))
            .collect(),
    }
}

/// Warns once for each saved resource a simulation phase changed: such a write is an edit the history
/// does not record.
pub fn report_simulation_writes(
    world: &World,
    phase_name: &'static str,
    before: &SavedResourceSnapshot,
    after: &SavedResourceSnapshot,
) {
    let changed_keys = find_changed_keys(before, after);
    if changed_keys.is_empty() {
        return;
    }

    let mut report = world.resource_mut::<SimulationWriteReport>();
    for type_key in changed_keys {
        if report.reported.insert((phase_name, type_key)) {
            log_warn!(
                "Phase {} changed the saved resource {} outside an edit; undo does not restore it",
                phase_name,
                type_key
            );
        }
    }
}

fn find_changed_keys(
    before: &SavedResourceSnapshot,
    after: &SavedResourceSnapshot,
) -> Vec<&'static str> {
    before
        .values
        .iter()
        .zip(&after.values)
        .filter(|((_, value_before), (_, value_after))| value_before != value_after)
        .map(|((type_key, _), _)| *type_key)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(values: &[(&'static str, &str)]) -> SavedResourceSnapshot {
        SavedResourceSnapshot {
            values: values
                .iter()
                .map(|(type_key, text)| (*type_key, ron::from_str(text).ok()))
                .collect(),
        }
    }

    #[test]
    fn only_the_resources_whose_saved_form_differs_are_changed() {
        let before = snapshot(&[
            ("probe_setting", "(level: 1.0)"),
            ("probe_view", "(visible: true)"),
        ]);
        let after = snapshot(&[
            ("probe_setting", "(level: 2.0)"),
            ("probe_view", "(visible: true)"),
        ]);

        assert_eq!(find_changed_keys(&before, &after), ["probe_setting"]);
        assert!(find_changed_keys(&before, &before).is_empty());
    }

    #[test]
    fn a_simulation_write_is_reported_once_for_its_phase() {
        let mut world = World::new();
        world.insert_resource(SimulationWriteReport::default());
        let before = snapshot(&[("probe_setting", "(level: 1.0)")]);
        let after = snapshot(&[("probe_setting", "(level: 2.0)")]);

        report_simulation_writes(&world, "timeline", &before, &after);
        report_simulation_writes(&world, "timeline", &before, &after);
        report_simulation_writes(&world, "view", &before, &after);

        assert_eq!(world.resource::<SimulationWriteReport>().reported.len(), 2);
    }
}
