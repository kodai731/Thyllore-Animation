use crate::ecs::component::{AvatarSetupState, MaterialTextureState};
use crate::ecs::resource::AvatarSetupWindowState;
use crate::ecs::systems::model_load_systems::find_active_model_component;
use crate::ecs::systems::phases::event_dispatch::avatar_setup::AvatarSetupEvent;
use crate::ecs::systems::{find_active_avatar_setup, find_active_material_save_state};
use crate::ecs::world::World;
use crate::platform::ui::form_window::{FormPlacement, FormWindow, TabsSection};
use thyllore_avatar_core::humanoid::GeometryWarning;
use thyllore_avatar_core::humanoid::RestPose;
use thyllore_vulkan_core::resource::GraphicsResources;

use super::export_rows::ExportView;
use super::humanoid_rows::HumanoidView;
use super::material_rows::MaterialView;
use super::stats_rows::StatsView;
use super::submesh_rows::SubmeshesView;

fn avatar_setup_form(
    world: &World,
    _assets: &crate::asset::AssetStorage,
    _graphics: &GraphicsResources,
) -> Option<FormWindow> {
    if !world.resource::<AvatarSetupWindowState>().is_open {
        return None;
    }
    let state = find_active_avatar_setup(world).cloned().unwrap_or_default();
    let material_view = MaterialView::from_state(
        find_active_model_component::<MaterialTextureState>(world)
            .unwrap_or(&MaterialTextureState::default()),
        find_active_material_save_state(world),
    );
    let tabs: Vec<(
        &'static str,
        Vec<Box<dyn crate::platform::ui::form_window::FormSection>>,
    )> = vec![
        (
            "Humanoid",
            vec![crate::platform::ui::form_window::rows_section(
                super::humanoid_rows::rows(),
                HumanoidView::from_state(&state),
                |_, _, _| {},
            )],
        ),
        (
            "Materials",
            vec![crate::platform::ui::form_window::rows_section(
                super::material_rows::rows(),
                material_view,
                |_, _, _| {},
            )],
        ),
        (
            "Submeshes",
            vec![crate::platform::ui::form_window::rows_section(
                super::submesh_rows::rows(),
                SubmeshesView::from_state(&state),
                commit_submeshes,
            )],
        ),
        (
            "Validation",
            vec![crate::platform::ui::form_window::rows_section(
                validation_rows(),
                ValidationView::from_state(&state),
                |_, _, _| {},
            )],
        ),
        (
            "Stats",
            vec![crate::platform::ui::form_window::rows_section(
                super::stats_rows::rows(),
                StatsView::from_state(&state),
                commit_stats,
            )],
        ),
        (
            "Export",
            vec![crate::platform::ui::form_window::rows_section(
                super::export_rows::rows(),
                ExportView::from_state(&state),
                commit_export,
            )],
        ),
    ];
    Some(FormWindow {
        title: "Avatar Setup",
        placement: FormPlacement::Floating {
            initial_size: [520.0, 600.0],
            on_close: close_avatar_setup,
        },
        sections: vec![Box::new(TabsSection {
            id: "##avatar_setup_tabs",
            tabs,
        })],
    })
}

crate::ui_window!("avatar_setup", Floating, 1, form = avatar_setup_form);

fn commit_submeshes(world: &World, shown: &SubmeshesView, view: &SubmeshesView) {
    if view.chain_gen != shown.chain_gen {
        world.send_command(AvatarSetupEvent::SetChainGenSettings {
            settings: view.chain_gen.clone(),
        });
    }
}

fn commit_stats(world: &World, shown: &StatsView, view: &StatsView) {
    if view.platform != shown.platform {
        world.send_command(AvatarSetupEvent::SetAvatarRankPlatform(view.platform));
    }
}

fn commit_export(world: &World, shown: &ExportView, view: &ExportView) {
    if view.body_collider_fit != shown.body_collider_fit {
        world.send_command(AvatarSetupEvent::SetBodyColliderFit(
            view.body_collider_fit.clone(),
        ));
    }
}

fn close_avatar_setup(world: &World) {
    if let Some(mut state) = world.get_resource_mut::<AvatarSetupWindowState>() {
        state.is_open = false;
    }
}

#[derive(Clone)]
pub(super) struct ValidationView {
    pub rest_pose: RestPose,
    pub issues: Vec<String>,
    pub warnings: Vec<String>,
    pub missing_bones: Vec<String>,
}

impl ValidationView {
    pub(super) fn from_state(state: &AvatarSetupState) -> Self {
        Self {
            rest_pose: state.rest_pose,
            issues: state.issues.iter().map(|i| i.to_string()).collect(),
            warnings: state
                .geometry_warnings
                .iter()
                .map(format_geometry_warning)
                .collect(),
            missing_bones: state.missing_bone_names.clone(),
        }
    }
}

fn validation_rows() -> Vec<crate::platform::ui::ui_rows::UiRow<ValidationView>> {
    vec![crate::platform::ui::ui_rows::UiRow::Canvas(draw_validation)]
}

fn draw_validation(ui: &imgui::Ui, _world: &World, view: &ValidationView) {
    ui.text(format!("Rest pose: {}", format_rest_pose(view.rest_pose)));
    ui.separator();

    ui.text(format!("Issues: {}", view.issues.len()));
    for issue in &view.issues {
        ui.bullet_text(issue.clone());
    }
    ui.separator();

    ui.text(format!("Warnings: {}", view.warnings.len()));
    for warning in &view.warnings {
        ui.bullet_text(warning.clone());
    }
    ui.separator();

    ui.text(format!("Missing bones: {}", view.missing_bones.len()));
    for bone_name in &view.missing_bones {
        ui.bullet_text(bone_name);
    }
}

fn format_rest_pose(rest_pose: RestPose) -> &'static str {
    match rest_pose {
        RestPose::TPose => "T-pose",
        RestPose::APose => "A-pose",
        RestPose::Unknown => "Unknown",
    }
}

fn format_geometry_warning(warning: &GeometryWarning) -> String {
    match warning {
        GeometryWarning::Asymmetric {
            left,
            right,
            distance,
        } => format!(
            "{} and {} are asymmetric (distance {:.3})",
            left.unity_name(),
            right.unity_name(),
            distance
        ),
        GeometryWarning::NotAscending { lower, upper } => {
            format!("{} is not below {}", lower.unity_name(), upper.unity_name())
        }
        GeometryWarning::LengthRatio {
            upper,
            lower,
            ratio,
        } => format!(
            "{} / {} length ratio {:.2} is out of range",
            upper.unity_name(),
            lower.unity_name(),
            ratio
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::events::UiCommandQueue;
    use thyllore_anim_core::spring_bone::CapsuleFitParams;
    use thyllore_avatar_core::vrchat::Platform;

    fn sent_command_count(world: &World) -> usize {
        world.resource_mut::<UiCommandQueue>().drain().count()
    }

    #[test]
    fn test_commit_export_no_change() {
        let mut world = World::new();
        world.insert_resource(UiCommandQueue::default());
        let view = ExportView {
            body_collider_fit: CapsuleFitParams::default(),
        };

        commit_export(&world, &view, &view);

        assert_eq!(sent_command_count(&world), 0);
    }

    #[test]
    fn test_commit_export_change() {
        let mut world = World::new();
        world.insert_resource(UiCommandQueue::default());
        let shown = ExportView {
            body_collider_fit: Default::default(),
        };
        let mut changed = CapsuleFitParams::default();
        changed.min_vertex_count += 1;
        let view = ExportView {
            body_collider_fit: changed,
        };

        commit_export(&world, &shown, &view);

        assert_eq!(sent_command_count(&world), 1);
    }

    #[test]
    fn test_commit_stats_no_change() {
        let world = World::new();
        let shown = StatsView {
            platform: Platform::Pc,
            rank: None,
        };
        commit_stats(&world, &shown, &shown);
    }

    #[test]
    fn test_commit_stats_change() {
        let mut world = World::new();
        world.insert_resource(crate::ecs::events::EventQueue::<
            Box<dyn crate::ecs::events::UiCommand>,
        >::default());
        let shown = StatsView {
            platform: Platform::Pc,
            rank: None,
        };
        let view = StatsView {
            platform: Platform::Quest,
            rank: None,
        };
        commit_stats(&world, &shown, &view);
    }

    #[test]
    fn test_close_avatar_setup() {
        let mut world = World::new();
        world.insert_resource(AvatarSetupWindowState { is_open: true });

        close_avatar_setup(&world);

        assert!(!world.resource::<AvatarSetupWindowState>().is_open);
    }

    #[test]
    fn every_section_has_unique_labels() {
        use crate::platform::ui::ui_rows::find_duplicate_labels;
        assert!(
            find_duplicate_labels(&crate::platform::ui::avatar_setup::humanoid_rows::rows())
                .is_empty()
        );
        assert!(
            find_duplicate_labels(&crate::platform::ui::avatar_setup::material_rows::rows())
                .is_empty()
        );
        assert!(
            find_duplicate_labels(&crate::platform::ui::avatar_setup::submesh_rows::rows())
                .is_empty()
        );
        assert!(
            find_duplicate_labels(&crate::platform::ui::avatar_setup::stats_rows::rows())
                .is_empty()
        );
        assert!(
            find_duplicate_labels(&crate::platform::ui::avatar_setup::export_rows::rows())
                .is_empty()
        );
    }
}
