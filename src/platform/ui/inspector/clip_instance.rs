use crate::ecs::component::ClipSchedule;
use crate::ecs::resource::ClipLibrary;
use crate::ecs::systems::clip_schedule_find_group;
use crate::ecs::systems::phases::event_dispatch::clip_instance::ClipInstanceEvent;
use crate::ecs::systems::phases::event_dispatch::scalar_curve::ScalarCurveEvent;
use crate::ecs::systems::timeline::clip_instance::find_inspected_clip_instance;
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::editable::{
    BlendMode, ClipGroupId, ClipInstanceId, Extrapolation, SourceClipId,
};

use crate::platform::ui::form_window::{rows_section, FormSection};
use crate::platform::ui::ui_rows::{ChoiceOption, UiRow};

const NO_GROUP_LABEL: &str = "No Group";
const MAX_CLIP_LENGTH_SECONDS: f32 = 3600.0;

#[derive(Clone, Debug, PartialEq)]
struct ClipInstanceView {
    entity: Entity,
    instance_id: ClipInstanceId,
    source_id: SourceClipId,
    clip_name: String,
    length_seconds: Option<f32>,
    weight: f32,
    blend_mode: BlendMode,
    extrapolation: Extrapolation,
    group_id: Option<ClipGroupId>,
    groups: Vec<(ClipGroupId, String)>,
}

pub(super) fn clip_instance_section(world: &World) -> Option<Box<dyn FormSection>> {
    let view = read_inspected_clip_instance(world)?;

    Some(rows_section(
        vec![UiRow::Group {
            title: "Clip Instance".into(),
            initially_open: true,
            rows: clip_instance_rows(&view),
        }],
        view,
        commit_clip_instance_view,
    ))
}

fn read_inspected_clip_instance(world: &World) -> Option<ClipInstanceView> {
    let (entity, instance_id) = find_inspected_clip_instance(world)?;
    let schedule = world.get_component::<ClipSchedule>(entity)?;
    let instance = schedule
        .instances
        .iter()
        .find(|instance| instance.instance_id == instance_id)?;
    let clip_library = world.get_resource::<ClipLibrary>()?;

    Some(ClipInstanceView {
        entity,
        instance_id,
        source_id: instance.source_id,
        clip_name: clip_library
            .get_source(instance.source_id)
            .map(|source| source.name().to_string())
            .unwrap_or_else(|| format!("Clip {}", instance.source_id)),
        length_seconds: clip_library
            .get(instance.source_id)
            .map(|clip| clip.duration),
        weight: instance.weight,
        blend_mode: instance.blend_mode,
        extrapolation: instance.extrapolation,
        group_id: clip_schedule_find_group(&schedule, instance_id).map(|group| group.id),
        groups: schedule
            .groups
            .iter()
            .map(|group| (group.id, group.name.clone()))
            .collect(),
    })
}

fn clip_instance_rows(view: &ClipInstanceView) -> Vec<UiRow<ClipInstanceView>> {
    let mut rows = vec![UiRow::Canvas(|ui, _, view: &ClipInstanceView| {
        ui.text(&view.clip_name)
    })];

    if view.length_seconds.is_some() {
        rows.extend(clip_length_rows());
    }

    rows.extend([
        UiRow::Slider {
            label: "Weight",
            min: 0.0,
            max: 1.0,
            format: "%.2f",
            get: |view: &ClipInstanceView| view.weight,
            set: |view: &mut ClipInstanceView, weight| view.weight = weight,
        },
        crate::variant_choice_row!("Blend Mode", ClipInstanceView, BlendMode, blend_mode),
        crate::variant_choice_row!(
            "Extrapolation",
            ClipInstanceView,
            Extrapolation,
            extrapolation
        ),
        UiRow::Tooltip(
            "What the clip poses outside its range: nothing, both ends, or only its end. \
             The next clip on the same track ends the hold",
        ),
    ]);

    if !view.groups.is_empty() {
        rows.push(group_row());
    }

    rows.push(UiRow::Action {
        label: "Duplicate",
        enabled: |_, _: &ClipInstanceView| true,
        on_click: |view: &ClipInstanceView| {
            Box::new(ClipInstanceEvent::Duplicate {
                entity: view.entity,
                instance_id: view.instance_id,
            })
        },
    });

    rows
}

fn clip_length_rows() -> [UiRow<ClipInstanceView>; 2] {
    [
        UiRow::FloatInput {
            label: "Length (s)",
            format: "%.2f",
            get: |view: &ClipInstanceView| view.length_seconds.unwrap_or(0.0),
            set: |view: &mut ClipInstanceView, seconds| {
                view.length_seconds = Some(seconds.clamp(0.0, MAX_CLIP_LENGTH_SECONDS));
            },
        },
        UiRow::Tooltip(
            "Clip length: keyframes extend it, this value keeps it at least this long \
             (raise it to lengthen the loop of a clip without keys)",
        ),
    ]
}

fn group_row() -> UiRow<ClipInstanceView> {
    UiRow::Choice {
        label: "Group",
        options: |_, view: &ClipInstanceView| {
            let no_group = ChoiceOption {
                label: NO_GROUP_LABEL.to_string(),
                selected: view.group_id.is_none(),
            };
            let groups = view.groups.iter().map(|(group_id, name)| ChoiceOption {
                label: name.clone(),
                selected: view.group_id == Some(*group_id),
            });
            std::iter::once(no_group).chain(groups).collect()
        },
        pick: |view: &mut ClipInstanceView, index| {
            view.group_id = index
                .checked_sub(1)
                .and_then(|group_index| view.groups.get(group_index))
                .map(|(group_id, _)| *group_id);
        },
    }
}

fn commit_clip_instance_view(world: &World, shown: &ClipInstanceView, view: &ClipInstanceView) {
    let entity = view.entity;
    let instance_id = view.instance_id;

    if let Some(seconds) = view
        .length_seconds
        .filter(|_| shown.length_seconds != view.length_seconds)
    {
        world.send_command(ScalarCurveEvent::ClipSetMinDuration {
            source_id: view.source_id,
            seconds,
        });
    }
    if shown.weight != view.weight {
        world.send_command(ClipInstanceEvent::SetWeight {
            entity,
            instance_id,
            weight: view.weight,
        });
    }
    if shown.blend_mode != view.blend_mode {
        world.send_command(ClipInstanceEvent::SetBlendMode {
            entity,
            instance_id,
            blend_mode: view.blend_mode,
        });
    }
    if shown.extrapolation != view.extrapolation {
        world.send_command(ClipInstanceEvent::SetExtrapolation {
            entity,
            instance_id,
            extrapolation: view.extrapolation,
        });
    }

    match (shown.group_id, view.group_id) {
        (shown_group, picked_group) if shown_group == picked_group => {}
        (_, Some(group_id)) => world.send_command(ClipInstanceEvent::GroupAddInstance {
            entity,
            group_id,
            instance_id,
        }),
        (Some(group_id), None) => world.send_command(ClipInstanceEvent::GroupRemoveInstance {
            entity,
            group_id,
            instance_id,
        }),
        (None, None) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::events::UiCommandQueue;
    use crate::platform::ui::ui_rows::{find_duplicate_labels, visible_labels};

    fn view_in_groups(groups: Vec<(ClipGroupId, String)>) -> ClipInstanceView {
        ClipInstanceView {
            entity: 0u64,
            instance_id: 1,
            source_id: 1,
            clip_name: "walk".to_string(),
            length_seconds: Some(2.0),
            weight: 1.0,
            blend_mode: BlendMode::Override,
            extrapolation: Extrapolation::Hold,
            group_id: None,
            groups,
        }
    }

    fn count_commands_sent(shown: &ClipInstanceView, view: &ClipInstanceView) -> usize {
        let mut world = World::new();
        world.insert_resource(UiCommandQueue::default());
        commit_clip_instance_view(&world, shown, view);
        let count = world.resource_mut::<UiCommandQueue>().drain().count();
        count
    }

    #[test]
    fn rows_have_unique_labels_and_show_extrapolation() {
        let rows = clip_instance_rows(&view_in_groups(vec![(1, "upper".to_string())]));

        assert!(find_duplicate_labels(&rows).is_empty());
        let labels = visible_labels(&rows);
        for label in [
            "Length (s)",
            "Weight",
            "Blend Mode",
            "Extrapolation",
            "Group",
        ] {
            assert!(labels.contains(&label), "{label}");
        }
    }

    #[test]
    fn group_row_is_hidden_without_groups() {
        let rows = clip_instance_rows(&view_in_groups(Vec::new()));

        assert!(!visible_labels(&rows).contains(&"Group"));
    }

    #[test]
    fn an_unchanged_view_sends_nothing() {
        let shown = view_in_groups(Vec::new());

        assert_eq!(count_commands_sent(&shown, &shown.clone()), 0);
    }

    #[test]
    fn each_changed_field_sends_one_command() {
        let shown = view_in_groups(vec![(1, "upper".to_string())]);
        let mut view = shown.clone();
        view.extrapolation = Extrapolation::Nothing;
        view.blend_mode = BlendMode::Additive;
        view.weight = 0.5;
        view.length_seconds = Some(3.0);
        view.group_id = Some(1);

        assert_eq!(count_commands_sent(&shown, &view), 5);
    }

    #[test]
    fn picking_no_group_leaves_the_current_group() {
        let mut shown = view_in_groups(vec![(1, "upper".to_string())]);
        shown.group_id = Some(1);
        let mut view = shown.clone();
        let UiRow::Choice { pick, .. } = group_row() else {
            panic!("group row is a choice");
        };

        pick(&mut view, 0);

        assert_eq!(view.group_id, None);
        assert_eq!(count_commands_sent(&shown, &view), 1);
    }
}
