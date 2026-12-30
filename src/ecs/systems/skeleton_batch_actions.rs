use anyhow::{anyhow, Result};
use glam::Vec3;

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::{
    AssetEditCommand, AssetEditQueue, HierarchyDisplayMode, HierarchyState, NamedSkeletonEdit,
};
use crate::ecs::systems::phases::event_dispatch::constraint::ConstraintEvent;
use crate::ecs::systems::phases::event_dispatch::edit_history::EditHistoryEvent;
use crate::ecs::systems::phases::event_dispatch::hierarchy::HierarchyEvent;
use crate::ecs::systems::phases::event_dispatch::timeline::TimelineEvent;
use crate::ecs::systems::{displayed_skeleton_id, find_active_skeleton};
use crate::ecs::world::World;
use thyllore_anim_core::{BoneId, Skeleton};
use thyllore_vulkan_core::resource::GraphicsResources;

use super::batch_run_systems::{unit_action_parse, BatchAction};

#[derive(Debug, Default)]
struct SetBoneKey;

impl BatchAction for SetBoneKey {
    fn name(&self) -> &'static str {
        "set_bone_key"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(TimelineEvent::BoneSetKey);
    }
}

#[derive(Debug, Default)]
struct Undo;

impl BatchAction for Undo {
    fn name(&self) -> &'static str {
        "undo"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(EditHistoryEvent::Undo);
    }
}

#[derive(Debug, Default)]
struct Redo;

impl BatchAction for Redo {
    fn name(&self) -> &'static str {
        "redo"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(EditHistoryEvent::Redo);
    }
}

#[derive(Debug, Default)]
struct CreateTestConstraints;

impl BatchAction for CreateTestConstraints {
    fn name(&self) -> &'static str {
        "create_test_constraints"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(ConstraintEvent::CreateTestConstraints);
    }
}

fn resolve_bone(skeleton: &Skeleton, name: &str) -> Result<BoneId> {
    skeleton
        .bone_name_to_id
        .get(name)
        .copied()
        .ok_or_else(|| anyhow!("bone \"{name}\" not found"))
}

/// Turns the names into ids of the displayed skeleton as it is now.
pub fn resolve_named_skeleton_edit(
    world: &World,
    assets: &AssetStorage,
    edit: NamedSkeletonEdit,
) -> Result<AssetEditCommand> {
    let skeleton_id = displayed_skeleton_id(world)
        .ok_or_else(|| anyhow!("skeleton edit {edit:?} needs a displayed skeleton"))?;
    let skeleton = assets
        .get_skeleton_by_skeleton_id(skeleton_id)
        .ok_or_else(|| anyhow!("skeleton {skeleton_id} is not loaded"))?;

    Ok(match edit {
        NamedSkeletonEdit::AddBone {
            parent,
            name,
            local_offset,
        } => AssetEditCommand::AddBone {
            skeleton_id,
            parent: resolve_bone(skeleton, &parent)?,
            name,
            local_offset,
        },
        NamedSkeletonEdit::RemoveBone { bone } => AssetEditCommand::RemoveBones {
            skeleton_id,
            bones: vec![resolve_bone(skeleton, &bone)?],
        },
        NamedSkeletonEdit::ReparentBone { bone, parent } => AssetEditCommand::ReparentBones {
            skeleton_id,
            bones: vec![resolve_bone(skeleton, &bone)?],
            parent: parent
                .map(|parent| resolve_bone(skeleton, &parent))
                .transpose()?,
        },
        NamedSkeletonEdit::SetBoneOffset { bone, local_offset } => {
            AssetEditCommand::SetBoneOffset {
                skeleton_id,
                bone: resolve_bone(skeleton, &bone)?,
                local_offset,
            }
        }
    })
}

#[derive(Debug, thyllore_history_core::EditLabel)]
struct QueueSkeletonEdit(NamedSkeletonEdit);

impl UiCommand for QueueSkeletonEdit {
    fn apply(self: Box<Self>, world: &mut World, _: &mut AssetStorage, _: &GraphicsResources) {
        world
            .resource_mut::<AssetEditQueue>()
            .push(AssetEditCommand::EditSkeletonByName(self.0));
    }
}

#[derive(Debug)]
struct QueuedSkeletonEdit {
    name: &'static str,
    edit: NamedSkeletonEdit,
}

impl BatchAction for QueuedSkeletonEdit {
    fn name(&self) -> &'static str {
        self.name
    }
    fn apply(&self, world: &mut World) {
        world.send_command(QueueSkeletonEdit(self.edit.clone()));
    }
}

fn parse_offset(parts: &[&str], usage: &str) -> Result<Vec3> {
    let [x, y, z] = parts else {
        return Err(anyhow!("{usage}"));
    };
    let parse = |text: &str| -> Result<f32> {
        text.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| anyhow!("{usage}"))
    };
    Ok(Vec3::new(parse(x)?, parse(y)?, parse(z)?))
}

fn non_empty(text: &str, usage: &str) -> Result<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("{usage}"));
    }
    Ok(trimmed.to_string())
}

const ADD_BONE_USAGE: &str = "add_bone expects add_bone=<parent>,<name>,<x>,<y>,<z>";

fn add_bone_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("add_bone=")?;
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() != 5 {
        return Some(Err(anyhow!("{ADD_BONE_USAGE}")));
    }
    let edit = (|| -> Result<NamedSkeletonEdit> {
        Ok(NamedSkeletonEdit::AddBone {
            parent: non_empty(parts[0], ADD_BONE_USAGE)?,
            name: non_empty(parts[1], ADD_BONE_USAGE)?,
            local_offset: parse_offset(&parts[2..], ADD_BONE_USAGE)?,
        })
    })();
    Some(edit.map(|edit| {
        Box::new(QueuedSkeletonEdit {
            name: "add_bone",
            edit,
        }) as Box<dyn BatchAction>
    }))
}

const REMOVE_BONE_USAGE: &str = "remove_bone expects remove_bone=<name>";

fn remove_bone_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("remove_bone=")?;
    Some(non_empty(spec, REMOVE_BONE_USAGE).map(|bone| {
        Box::new(QueuedSkeletonEdit {
            name: "remove_bone",
            edit: NamedSkeletonEdit::RemoveBone { bone },
        }) as Box<dyn BatchAction>
    }))
}

const REPARENT_BONE_USAGE: &str =
    "reparent_bone expects reparent_bone=<name>,<parent> or reparent_bone=<name> for the skeleton root";

fn reparent_bone_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("reparent_bone=")?;
    let (bone, parent) = match spec.split_once(',') {
        Some((bone, parent)) => (bone, Some(parent)),
        None => (spec, None),
    };
    let edit = (|| -> Result<NamedSkeletonEdit> {
        Ok(NamedSkeletonEdit::ReparentBone {
            bone: non_empty(bone, REPARENT_BONE_USAGE)?,
            parent: parent
                .map(|name| non_empty(name, REPARENT_BONE_USAGE))
                .transpose()?,
        })
    })();
    Some(edit.map(|edit| {
        Box::new(QueuedSkeletonEdit {
            name: "reparent_bone",
            edit,
        }) as Box<dyn BatchAction>
    }))
}

const SET_BONE_OFFSET_USAGE: &str = "set_bone_offset expects set_bone_offset=<name>,<x>,<y>,<z>";

fn set_bone_offset_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("set_bone_offset=")?;
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() != 4 {
        return Some(Err(anyhow!("{SET_BONE_OFFSET_USAGE}")));
    }
    let edit = (|| -> Result<NamedSkeletonEdit> {
        Ok(NamedSkeletonEdit::SetBoneOffset {
            bone: non_empty(parts[0], SET_BONE_OFFSET_USAGE)?,
            local_offset: parse_offset(&parts[1..], SET_BONE_OFFSET_USAGE)?,
        })
    })();
    Some(edit.map(|edit| {
        Box::new(QueuedSkeletonEdit {
            name: "set_bone_offset",
            edit,
        }) as Box<dyn BatchAction>
    }))
}

fn find_active_bone_named(world: &World, assets: &AssetStorage, name: &str) -> Option<BoneId> {
    find_active_skeleton(world, assets)?
        .bone_name_to_id
        .get(name)
        .copied()
}

#[derive(Debug, thyllore_history_core::EditLabel)]
struct SelectBoneByName(String);

impl UiCommand for SelectBoneByName {
    fn apply(
        self: Box<Self>,
        world: &mut World,
        assets: &mut AssetStorage,
        graphics: &GraphicsResources,
    ) {
        let Some(bone_id) = find_active_bone_named(world, assets, &self.0) else {
            msg_warn!("select_bone: no bone named '{}'", self.0);
            return;
        };
        world.resource_mut::<HierarchyState>().display_mode = HierarchyDisplayMode::Bones;
        Box::new(HierarchyEvent::SelectBone(bone_id)).apply(world, assets, graphics);
    }
}

#[derive(Debug)]
struct SelectBone(String);

impl BatchAction for SelectBone {
    fn name(&self) -> &'static str {
        "select_bone"
    }
    fn apply(&self, world: &mut World) {
        world.send_command(SelectBoneByName(self.0.clone()));
    }
}

const SELECT_BONE_USAGE: &str = "select_bone expects select_bone=<name>";

fn select_bone_parse(text: &str) -> Option<Result<Box<dyn BatchAction>>> {
    let spec = text.strip_prefix("select_bone=")?;
    Some(
        non_empty(spec, SELECT_BONE_USAGE)
            .map(|bone| Box::new(SelectBone(bone)) as Box<dyn BatchAction>),
    )
}

crate::batch_action!("add_bone", add_bone_parse);
crate::batch_action!("select_bone", select_bone_parse);
crate::batch_action!("remove_bone", remove_bone_parse);
crate::batch_action!("reparent_bone", reparent_bone_parse);
crate::batch_action!("set_bone_offset", set_bone_offset_parse);
crate::batch_action!("set_bone_key", unit_action_parse::<SetBoneKey>);
crate::batch_action!("undo", unit_action_parse::<Undo>);
crate::batch_action!("redo", unit_action_parse::<Redo>);
crate::batch_action!(
    "create_test_constraints",
    unit_action_parse::<CreateTestConstraints>
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::resource::EntitySelection;

    #[test]
    fn add_bone_parses_parent_name_and_offset() {
        let action = add_bone_parse("add_bone=Head,hair_root,0,0.1,0")
            .expect("prefix matches")
            .expect("spec is valid");
        assert_eq!(action.name(), "add_bone");
    }

    #[test]
    fn malformed_specs_are_rejected() {
        for spec in [
            "add_bone=Head,hair_root,0,0.1",
            "add_bone=,hair_root,0,0.1,0",
            "add_bone=Head,hair_root,0,nan,0",
            "remove_bone= ",
            "reparent_bone= ",
            "reparent_bone=Head, ",
            "set_bone_offset=Head,1,2",
        ] {
            let parsed = add_bone_parse(spec)
                .or_else(|| remove_bone_parse(spec))
                .or_else(|| reparent_bone_parse(spec))
                .or_else(|| set_bone_offset_parse(spec))
                .expect("prefix matches");
            assert!(parsed.is_err(), "{spec}");
        }
    }

    fn world_displaying_a_chain_of_three() -> (World, AssetStorage) {
        use crate::asset::SkeletonAsset;
        use crate::ecs::resource::BoneGizmoData;

        const SKELETON: thyllore_anim_core::SkeletonId = 4;
        let mut skeleton = Skeleton::new("chain");
        skeleton.id = SKELETON;
        let root = skeleton.add_bone("root", None);
        skeleton.add_bone("first", Some(root));
        skeleton.add_bone("second", Some(root));

        let mut assets = AssetStorage::new();
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id: SKELETON,
            skeleton,
        });
        let mut world = World::new();
        world.insert_resource(AssetEditQueue::default());
        world.insert_resource(BoneGizmoData {
            cached_skeleton_id: Some(SKELETON),
            ..Default::default()
        });

        (world, assets)
    }

    fn spawn_model_with_bones(
        world: &mut World,
        assets: &mut AssetStorage,
        bone_names: &[&str],
    ) -> crate::ecs::world::Entity {
        use crate::asset::SkeletonAsset;
        use crate::ecs::component::ImportedModel;
        use crate::ecs::systems::model_load_systems::spawn_loaded_model_for_test;

        let skeleton_id = assets.allocate_skeleton_id();
        let mut skeleton = Skeleton::new("model");
        skeleton.id = skeleton_id;
        for bone_name in bone_names {
            skeleton.add_bone(bone_name, None);
        }
        assets.add_skeleton(SkeletonAsset {
            id: 0,
            skeleton_id,
            skeleton,
        });

        let model_entity = spawn_loaded_model_for_test(world, "model.fbx");
        world.insert_component(
            model_entity,
            ImportedModel {
                skeleton_ids: vec![skeleton_id],
                ..ImportedModel::default()
            },
        );
        model_entity
    }

    #[test]
    fn a_bone_name_is_resolved_in_the_model_the_selection_belongs_to() {
        let mut world = World::new();
        let mut assets = AssetStorage::new();
        let first_model = spawn_model_with_bones(&mut world, &mut assets, &["root", "arm"]);
        let second_model =
            spawn_model_with_bones(&mut world, &mut assets, &["root", "tail", "arm"]);
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntitySelection::default());

        assert_eq!(find_active_bone_named(&world, &assets, "arm"), None);

        world.resource_mut::<EntitySelection>().selected_entity = Some(first_model);
        assert_eq!(find_active_bone_named(&world, &assets, "arm"), Some(1));
        assert_eq!(find_active_bone_named(&world, &assets, "tail"), None);

        world.resource_mut::<EntitySelection>().selected_entity = Some(second_model);
        assert_eq!(find_active_bone_named(&world, &assets, "arm"), Some(2));
    }

    #[test]
    fn a_batch_skeleton_edit_is_queued_by_name() {
        let (mut world, mut assets) = world_displaying_a_chain_of_three();
        let edit = NamedSkeletonEdit::RemoveBone {
            bone: "second".to_string(),
        };

        Box::new(QueueSkeletonEdit(edit)).apply(
            &mut world,
            &mut assets,
            &GraphicsResources::default(),
        );

        let queued = world.resource_mut::<AssetEditQueue>().take();
        assert!(matches!(
            queued.as_slice(),
            [AssetEditCommand::EditSkeletonByName(
                NamedSkeletonEdit::RemoveBone { .. }
            )]
        ));
    }

    #[test]
    fn a_named_bone_resolves_to_its_id_after_the_edits_before_it() {
        let (world, mut assets) = world_displaying_a_chain_of_three();
        let remove_second = NamedSkeletonEdit::RemoveBone {
            bone: "second".to_string(),
        };
        let skeleton = &mut assets.skeletons.values_mut().next().unwrap().skeleton;
        skeleton.remove_bone(1).unwrap();

        let resolved = resolve_named_skeleton_edit(&world, &assets, remove_second).unwrap();

        assert!(matches!(
            resolved,
            AssetEditCommand::RemoveBones { ref bones, .. } if bones == &[1]
        ));
    }

    #[test]
    fn remove_and_offset_parse() {
        assert_eq!(
            remove_bone_parse("remove_bone=hair_00_01")
                .unwrap()
                .unwrap()
                .name(),
            "remove_bone"
        );
        for spec in ["reparent_bone=hair_00_01,Head", "reparent_bone=hair_00_01"] {
            assert_eq!(
                reparent_bone_parse(spec).unwrap().unwrap().name(),
                "reparent_bone"
            );
        }
        assert_eq!(
            set_bone_offset_parse("set_bone_offset=hair_00_01,0,-5,0")
                .unwrap()
                .unwrap()
                .name(),
            "set_bone_offset"
        );
    }
}
