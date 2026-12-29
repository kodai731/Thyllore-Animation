use crate::asset::AssetStorage;
use crate::ecs::resource::{EntitySelection, LayoutSnapshot};
use crate::ecs::systems::collect_inspector_data;
use crate::ecs::world::World;
use thyllore_vulkan_core::resource::GraphicsResources;

use super::blend_shape::blend_shape_sections;
use super::bone::bone_section;
use super::clip_instance::clip_instance_section;
use super::constraint::constraint_section;
use super::sections::{entity_sections, no_selection_section};
use super::spring_bone::{bone_spring_section, mesh_spring_section, spring_bone_section};
use super::target::{inspector_target, InspectorTarget};
use crate::platform::ui::form_window::{FormPlacement, FormSection, FormWindow};

fn inspector_form(
    world: &World,
    assets: &AssetStorage,
    graphics: &GraphicsResources,
) -> Option<FormWindow> {
    let layout = world.resource::<LayoutSnapshot>().clone();
    let placement = FormPlacement::Docked {
        position: [layout.inspector_x, 0.0],
        size: [layout.inspector_width, layout.main_height],
    };
    let hierarchy_state = world.resource::<EntitySelection>().clone();

    let target_sections = match inspector_target(world, &hierarchy_state) {
        Some(InspectorTarget::Entity(entity)) => {
            let data = collect_inspector_data(world, entity, assets, graphics);
            let mut sections: Vec<Box<dyn FormSection>> = entity_sections(world, &data);
            sections.push(constraint_section(world, assets, None));
            sections.extend(mesh_spring_section(world, assets, graphics, entity));
            sections.push(spring_bone_section(world, assets));
            sections.extend(blend_shape_sections(world, entity, assets, graphics));
            sections
        }
        Some(InspectorTarget::Bone(bone_id)) => vec![
            bone_section(world, assets, bone_id),
            bone_spring_section(world, assets, bone_id),
            constraint_section(world, assets, Some(bone_id)),
        ],
        None => Vec::new(),
    };

    let mut sections: Vec<Box<dyn FormSection>> = clip_instance_section(world)
        .into_iter()
        .chain(target_sections)
        .collect();
    if sections.is_empty() {
        sections.push(no_selection_section());
    }

    Some(FormWindow {
        title: "Inspector",
        placement,
        sections,
    })
}

crate::ui_window!("inspector", Side, 3, form = inspector_form);
