use crate::asset::AssetStorage;
use crate::ecs::systems::find_active_skeleton;
use crate::ecs::world::World;
use thyllore_anim_core::BoneId;

use crate::platform::ui::ui_rows::ChoiceOption;

/// The bones of the model the editor works on, as the choices of a bone field.
pub(super) fn collect_bone_list(world: &World, assets: &AssetStorage) -> Vec<(BoneId, String)> {
    let Some(skeleton) = find_active_skeleton(world, assets) else {
        return Vec::new();
    };

    skeleton
        .bones
        .iter()
        .map(|bone| (bone.id, bone.name.clone()))
        .collect()
}

pub(super) fn bone_options(
    bones: &[(BoneId, String)],
    selected_bone: Option<BoneId>,
    current: BoneId,
) -> Vec<ChoiceOption> {
    bones
        .iter()
        .map(|(bone_id, name)| {
            let prefix = if selected_bone == Some(*bone_id) {
                "* "
            } else {
                ""
            };
            ChoiceOption {
                label: format!("{}{}", prefix, name),
                selected: *bone_id == current,
            }
        })
        .collect()
}
