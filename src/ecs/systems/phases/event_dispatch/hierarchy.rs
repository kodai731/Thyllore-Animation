use glam::Vec3;

use crate::asset::AssetStorage;
use crate::ecs::events::UiCommand;
use crate::ecs::resource::BoneGizmoData;
use crate::ecs::resource::CurveEditorState;
use crate::ecs::resource::HierarchyDisplayMode;
use crate::ecs::resource::{
    AssetEditCommand, AssetEditQueue, ClipLibrary, EntityRemovalCommand, EntityRemovalQueue,
    HierarchyState, TimelineState,
};
use crate::ecs::resource::{BoneDisplayStyle, BoneDrawMode};
use crate::ecs::systems::{
    collapse_entity, deselect_bones, displayed_bone_id, expand_entity, hierarchy_collapse_bone,
    hierarchy_deselect_all, hierarchy_expand_bone, hierarchy_reveal_bone, hierarchy_select,
    hierarchy_toggle_selection, navigate_hierarchy, rename_entity, resolve_mesh_bone_id,
    resolve_transform_entity, update_entity_scale, update_entity_translation,
    update_entity_visible, TreeNavigation, TreeSelection,
};
use crate::ecs::world::Visibility;
use crate::ecs::world::{Children, Entity, Name, Parent, Transform, World};
use glam::Quat;
use thyllore_anim_core::BoneId;
use thyllore_vulkan_core::resource::GraphicsResources;

#[derive(Clone, Debug)]
pub enum HierarchyEvent {
    SelectEntity(Entity),
    DeselectAll,
    ToggleEntitySelection(Entity),
    DeleteSelectedEntities,
    ExpandEntity(Entity),
    CollapseEntity(Entity),
    SetSearchFilter(String),
    SetHierarchyDisplayMode(HierarchyDisplayMode),
    SelectBone(BoneId),
    /// Selects the bone, switches the hierarchy to its Bones tab and scrolls to it
    RevealBone(BoneId),
    DeselectBone,
    ExpandBone(BoneId),
    CollapseBone(BoneId),
    SetEntityVisible(Entity, Visibility),
    SetEntityTranslation(Entity, Vec3),
    SetEntityRotation(Entity, Quat),
    SetEntityScale(Entity, Vec3),
    RenameEntity(Entity, String),
    NavigateTree {
        navigation: TreeNavigation,
        page_rows: usize,
    },
    ScrollToSelectionDone,
    SetBoneDisplayStyle(BoneDisplayStyle),
    SetBoneDrawMode(BoneDrawMode),
    SetBoneInFront(bool),
    SetBoneDistanceScaling(bool),
    SetBoneDistanceScaleFactor(f32),
    AddChildBone {
        parent: BoneId,
        name: String,
        local_offset: Vec3,
    },
    SetBoneOffset(BoneId, Vec3),
    DeleteBone(BoneId),
}

impl UiCommand for HierarchyEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        dispatch_hierarchy_events(&[*self], world, assets);
    }
}

fn dispatch_hierarchy_events(events: &[HierarchyEvent], world: &mut World, assets: &AssetStorage) {
    dispatch_hierarchy_entity_events(events, world);
    dispatch_hierarchy_bone_events(events, world, assets);
    queue_skeleton_edits(events, world, assets);
    sync_curve_editor_on_selection(events, world, assets);
    dispatch_hierarchy_navigation_events(events, world, assets);
}

fn bone_name(assets: &AssetStorage, bone_id: BoneId) -> Option<String> {
    assets
        .skeletons
        .values()
        .next()
        .and_then(|asset| asset.skeleton.get_bone(bone_id))
        .map(|bone| bone.name.clone())
}

/// Skeleton edits touch skin data, so they are queued for `App` instead of applied here.
fn queue_skeleton_edits(events: &[HierarchyEvent], world: &mut World, assets: &AssetStorage) {
    for event in events {
        let command = match event {
            HierarchyEvent::AddChildBone {
                parent,
                name,
                local_offset,
            } => bone_name(assets, *parent).map(|parent| AssetEditCommand::AddBone {
                parent,
                name: name.clone(),
                local_offset: *local_offset,
            }),
            HierarchyEvent::SetBoneOffset(bone_id, local_offset) => bone_name(assets, *bone_id)
                .map(|bone| AssetEditCommand::SetBoneOffset {
                    bone,
                    local_offset: *local_offset,
                }),
            HierarchyEvent::DeleteBone(bone_id) => {
                bone_name(assets, *bone_id).map(|bone| AssetEditCommand::RemoveBone { bone })
            }
            _ => None,
        };
        if let Some(command) = command {
            world.resource_mut::<AssetEditQueue>().push(command);
        }
    }
}

fn dispatch_hierarchy_navigation_events(
    events: &[HierarchyEvent],
    world: &mut World,
    assets: &AssetStorage,
) {
    for event in events {
        match event {
            HierarchyEvent::NavigateTree {
                navigation,
                page_rows,
            } => match navigate_hierarchy(world, assets, *navigation, *page_rows) {
                TreeSelection::Entity(entity) => sync_curve_editor_on_selection(
                    &[HierarchyEvent::SelectEntity(entity)],
                    world,
                    assets,
                ),
                TreeSelection::Bone(bone_id) => {
                    dispatch_hierarchy_bone_events(
                        &[HierarchyEvent::SelectBone(bone_id)],
                        world,
                        assets,
                    );
                    sync_curve_editor_on_selection(
                        &[HierarchyEvent::SelectBone(bone_id)],
                        world,
                        assets,
                    );
                }
                TreeSelection::Unchanged => {}
            },
            HierarchyEvent::ScrollToSelectionDone => {
                world.resource_mut::<HierarchyState>().scroll_to_selected = false;
            }
            _ => {}
        }
    }
}

fn dispatch_hierarchy_entity_events(events: &[HierarchyEvent], world: &mut World) {
    for event in events {
        match event {
            HierarchyEvent::SelectEntity(entity) => {
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_select(&mut hierarchy_state, *entity);
            }

            HierarchyEvent::DeselectAll => {
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_deselect_all(&mut hierarchy_state);
            }

            HierarchyEvent::ToggleEntitySelection(entity) => {
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_toggle_selection(&mut hierarchy_state, *entity);
            }

            HierarchyEvent::ExpandEntity(entity) => {
                expand_entity(world, *entity);
            }

            HierarchyEvent::CollapseEntity(entity) => {
                collapse_entity(world, *entity);
            }

            HierarchyEvent::SetSearchFilter(filter) => {
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_state.search_filter = filter.clone();
            }

            HierarchyEvent::SetHierarchyDisplayMode(mode) => {
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_state.display_mode = *mode;
            }

            HierarchyEvent::SetEntityVisible(entity, visible) => {
                update_entity_visible(world, *entity, *visible);
            }

            HierarchyEvent::SetEntityTranslation(entity, translation) => {
                update_entity_translation(world, *entity, *translation);
            }

            HierarchyEvent::SetEntityRotation(entity, rotation) => {
                let target = resolve_transform_entity(world, *entity);
                if let Some(transform) = world.get_component_mut::<Transform>(target) {
                    transform.rotation = *rotation;
                }
            }

            HierarchyEvent::SetEntityScale(entity, scale) => {
                update_entity_scale(world, *entity, *scale);
            }

            HierarchyEvent::RenameEntity(entity, new_name) => {
                rename_entity(world, *entity, new_name.clone());
            }

            HierarchyEvent::DeleteSelectedEntities => delete_selected_entities(world),

            _ => {}
        }
    }
}

/// A selected bone leaves through the skeleton edit, which takes its subtree; any other entity is removed with its children.
fn delete_selected_entities(world: &mut World) {
    let mut selected: Vec<Entity> = world
        .resource::<HierarchyState>()
        .multi_selection
        .iter()
        .copied()
        .collect();
    selected.sort_unstable();
    let (bones, others): (Vec<Entity>, Vec<Entity>) = selected
        .into_iter()
        .partition(|&entity| displayed_bone_id(world, entity).is_some());

    for bone_entity in topmost_entities(world, &bones) {
        if let Some(name) = world.get_component::<Name>(bone_entity) {
            let bone = name.0.clone();
            world
                .resource_mut::<AssetEditQueue>()
                .push(AssetEditCommand::RemoveBone { bone });
        }
    }

    let mut entities = Vec::new();
    for entity in others {
        collect_entity_tree(world, entity, &mut entities);
    }
    if entities.is_empty() {
        return;
    }
    hierarchy_deselect_all(&mut world.resource_mut::<HierarchyState>());
    world
        .resource_mut::<EntityRemovalQueue>()
        .push(EntityRemovalCommand::DeleteEntities { entities });
}

fn topmost_entities(world: &World, entities: &[Entity]) -> Vec<Entity> {
    let has_listed_ancestor = |entity: Entity| {
        let mut ancestor = world.get_component::<Parent>(entity).map(|parent| parent.0);
        while let Some(current) = ancestor {
            if entities.contains(&current) {
                return true;
            }
            ancestor = world
                .get_component::<Parent>(current)
                .map(|parent| parent.0);
        }
        false
    };

    entities
        .iter()
        .copied()
        .filter(|&entity| !has_listed_ancestor(entity))
        .collect()
}

fn dispatch_hierarchy_bone_events(
    events: &[HierarchyEvent],
    world: &mut World,
    assets: &AssetStorage,
) {
    for event in events {
        match event {
            HierarchyEvent::SelectBone(bone_id) => {
                crate::ecs::systems::select_bone(world, *bone_id);
            }

            HierarchyEvent::RevealBone(bone_id) => {
                crate::ecs::systems::select_bone(world, *bone_id);
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_state.display_mode = HierarchyDisplayMode::Bones;
                if let Some(skeleton_asset) = assets.skeletons.values().next() {
                    hierarchy_reveal_bone(&mut hierarchy_state, &skeleton_asset.skeleton, *bone_id);
                }
            }

            HierarchyEvent::DeselectBone => deselect_bones(world),

            HierarchyEvent::ExpandBone(bone_id) => {
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_expand_bone(&mut hierarchy_state, *bone_id);
            }

            HierarchyEvent::CollapseBone(bone_id) => {
                let mut hierarchy_state = world.resource_mut::<HierarchyState>();
                hierarchy_collapse_bone(&mut hierarchy_state, *bone_id);
            }

            HierarchyEvent::SetBoneDisplayStyle(style) => {
                if let Some(mut bone_gizmo) = world.get_resource_mut::<BoneGizmoData>() {
                    bone_gizmo.display_style = *style;
                }
            }

            HierarchyEvent::SetBoneDrawMode(mode) => {
                if let Some(mut bone_gizmo) = world.get_resource_mut::<BoneGizmoData>() {
                    bone_gizmo.draw_mode = *mode;
                }
            }

            HierarchyEvent::SetBoneInFront(in_front) => {
                if let Some(mut bone_gizmo) = world.get_resource_mut::<BoneGizmoData>() {
                    bone_gizmo.in_front = *in_front;
                }
            }

            HierarchyEvent::SetBoneDistanceScaling(enabled) => {
                if let Some(mut bone_gizmo) = world.get_resource_mut::<BoneGizmoData>() {
                    bone_gizmo.distance_scaling_enabled = *enabled;
                }
            }

            HierarchyEvent::SetBoneDistanceScaleFactor(factor) => {
                if let Some(mut bone_gizmo) = world.get_resource_mut::<BoneGizmoData>() {
                    bone_gizmo.distance_scaling_factor = *factor;
                }
            }

            _ => {}
        }
    }
}

fn sync_curve_editor_on_selection(
    events: &[HierarchyEvent],
    world: &mut World,
    assets: &AssetStorage,
) {
    let is_open = world
        .get_resource::<CurveEditorState>()
        .map(|s| s.is_open)
        .unwrap_or(false);
    if !is_open {
        return;
    }

    for event in events {
        match event {
            HierarchyEvent::SelectEntity(entity) => {
                let clip_library = world.resource::<ClipLibrary>();
                let source_id = world.resource::<TimelineState>().current_clip_id;
                let bone_id =
                    resolve_mesh_bone_id(world, *entity, assets, &clip_library, source_id);
                drop(clip_library);

                if let Some(bone_id) = bone_id {
                    let mut editor = world.resource_mut::<CurveEditorState>();
                    editor.select_bone(bone_id);
                }
            }

            HierarchyEvent::SelectBone(bone_id) | HierarchyEvent::RevealBone(bone_id) => {
                let has_track = {
                    let clip_library = world.resource::<ClipLibrary>();
                    let source_id = world.resource::<TimelineState>().current_clip_id;
                    source_id
                        .and_then(|id| clip_library.get(id))
                        .map(|clip| clip.tracks.contains_key(bone_id))
                        .unwrap_or(false)
                };

                if has_track {
                    let mut editor = world.resource_mut::<CurveEditorState>();
                    editor.select_bone(*bone_id);
                }
            }

            _ => {}
        }
    }
}

fn collect_entity_tree(world: &World, entity: Entity, out: &mut Vec<Entity>) {
    if out.contains(&entity) {
        return;
    }
    out.push(entity);

    let children = world
        .get_component::<Children>(entity)
        .map(|c| c.0.clone())
        .unwrap_or_default();

    for child in children {
        collect_entity_tree(world, child, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::BoneEntity;
    use thyllore_anim_core::SkeletonId;

    const SKELETON: SkeletonId = 3;

    fn world_with_queues() -> World {
        let mut world = World::new();
        world.insert_resource(HierarchyState::default());
        world.insert_resource(AssetEditQueue::default());
        world.insert_resource(EntityRemovalQueue::default());
        let mut bone_gizmo = BoneGizmoData::default();
        bone_gizmo.cached_skeleton_id = Some(SKELETON);
        world.insert_resource(bone_gizmo);
        world
    }

    fn spawn_bone(
        world: &mut World,
        name: &str,
        bone_id: BoneId,
        parent: Option<Entity>,
    ) -> Entity {
        let entity = world.spawn();
        world.insert_component(entity, Name(name.to_string()));
        world.insert_component(
            entity,
            BoneEntity {
                skeleton_id: SKELETON,
                bone_id,
            },
        );
        if let Some(parent) = parent {
            world.insert_component(entity, Parent(parent));
            world.add_child(parent, entity);
        }
        entity
    }

    fn removed_bone_names(world: &World) -> Vec<String> {
        world
            .resource_mut::<AssetEditQueue>()
            .take()
            .into_iter()
            .filter_map(|command| match command {
                AssetEditCommand::RemoveBone { bone } => Some(bone),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn deleting_selected_bones_removes_each_topmost_bone_through_the_skeleton_edit() {
        let mut world = world_with_queues();
        let arm = spawn_bone(&mut world, "Arm", 0, None);
        let hand = spawn_bone(&mut world, "Hand", 1, Some(arm));
        let leg = spawn_bone(&mut world, "Leg", 2, None);
        {
            let mut state = world.resource_mut::<HierarchyState>();
            hierarchy_select(&mut state, arm);
            hierarchy_toggle_selection(&mut state, hand);
            hierarchy_toggle_selection(&mut state, leg);
        }

        delete_selected_entities(&mut world);

        assert_eq!(removed_bone_names(&world), vec!["Arm", "Leg"]);
        assert!(world.resource_mut::<EntityRemovalQueue>().take().is_empty());
    }

    #[test]
    fn deleting_a_selected_entity_removes_it_with_its_children() {
        let mut world = world_with_queues();
        let parent = world.spawn();
        let child = world.spawn();
        world.insert_component(child, Parent(parent));
        world.add_child(parent, child);
        hierarchy_select(&mut world.resource_mut::<HierarchyState>(), parent);

        delete_selected_entities(&mut world);

        let removals = world.resource_mut::<EntityRemovalQueue>().take();
        let [EntityRemovalCommand::DeleteEntities { entities }] = removals.as_slice() else {
            panic!("expected one removal, got {removals:?}");
        };
        assert_eq!(entities, &vec![parent, child]);
        assert!(removed_bone_names(&world).is_empty());
        assert_eq!(world.resource::<HierarchyState>().selected_entity, None);
    }
}
