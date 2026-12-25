use glam::Vec3;

use crate::asset::AssetStorage;
use crate::ecs::component::StructureLocked;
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
    collapse_entity, deselect_bones, displayed_bone_entity, displayed_bone_id,
    displayed_skeleton_id, displayed_skeleton_root, expand_entity, hierarchy_deselect_all,
    hierarchy_reveal_bone, hierarchy_select, hierarchy_toggle_selection, navigate_hierarchy,
    rename_entity, resolve_mesh_bone_id, update_entity_rotation, update_entity_scale,
    update_entity_translation, update_entity_visible, TreeNavigation,
};
use crate::ecs::world::Visibility;
use crate::ecs::world::{Children, Entity, Parent, World};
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
    /// `new_parent` is a bone entity of the same skeleton or the skeleton root entity
    ReparentBone {
        bone: Entity,
        new_parent: Entity,
    },
}

impl UiCommand for HierarchyEvent {
    fn apply(self: Box<Self>, world: &mut World, assets: &mut AssetStorage, _: &GraphicsResources) {
        dispatch_hierarchy_events(&[*self], world, assets);
    }
}

fn dispatch_hierarchy_events(events: &[HierarchyEvent], world: &mut World, assets: &AssetStorage) {
    dispatch_hierarchy_entity_events(events, world);
    dispatch_hierarchy_bone_events(events, world);
    queue_skeleton_edits(events, world);
    sync_curve_editor_on_selection(events, world, assets);
    dispatch_hierarchy_navigation_events(events, world, assets);
}

/// Skeleton edits touch skin data, so they are queued for `App` instead of applied here; the bones the
/// events name are bones of the displayed skeleton.
fn queue_skeleton_edits(events: &[HierarchyEvent], world: &mut World) {
    let Some(skeleton_id) = displayed_skeleton_id(world) else {
        return;
    };

    for event in events {
        let command = match event {
            HierarchyEvent::AddChildBone {
                parent,
                name,
                local_offset,
            } => Some(AssetEditCommand::AddBone {
                skeleton_id,
                parent: *parent,
                name: name.clone(),
                local_offset: *local_offset,
            }),
            HierarchyEvent::SetBoneOffset(bone, local_offset) => {
                Some(AssetEditCommand::SetBoneOffset {
                    skeleton_id,
                    bone: *bone,
                    local_offset: *local_offset,
                })
            }
            HierarchyEvent::DeleteBone(bone) => Some(AssetEditCommand::RemoveBones {
                skeleton_id,
                bones: vec![*bone],
            }),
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
            } => {
                if let Some(entity) = navigate_hierarchy(world, *navigation, *page_rows) {
                    sync_curve_editor_on_selection(
                        &[HierarchyEvent::SelectEntity(entity)],
                        world,
                        assets,
                    );
                }
            }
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
                update_entity_rotation(world, *entity, *rotation);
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

/// A selected bone leaves through the skeleton edit, which takes its subtree; any other entity is removed with
/// its children, unless it is structure locked and no edit is known for it.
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

    queue_bone_removal(world, &topmost_entities(world, &bones));

    let (locked, removable): (Vec<Entity>, Vec<Entity>) = others
        .into_iter()
        .partition(|&entity| world.has_component::<StructureLocked>(entity));
    if !locked.is_empty() {
        msg_warn!(
            "{} selected entities belong to an asset's structure and were not deleted",
            locked.len()
        );
    }

    let mut entities = Vec::new();
    for entity in removable {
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

fn queue_bone_removal(world: &mut World, bone_entities: &[Entity]) {
    let bones: Vec<BoneId> = bone_entities
        .iter()
        .filter_map(|&entity| displayed_bone_id(world, entity))
        .collect();
    let Some(skeleton_id) = displayed_skeleton_id(world).filter(|_| !bones.is_empty()) else {
        return;
    };

    world
        .resource_mut::<AssetEditQueue>()
        .push(AssetEditCommand::RemoveBones { skeleton_id, bones });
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

/// Dragging a selected bone moves every topmost selected bone; dragging an unselected one moves it alone.
fn dragged_bones(world: &World, dragged: Entity) -> Vec<Entity> {
    let mut selected: Vec<Entity> = world
        .resource::<HierarchyState>()
        .multi_selection
        .iter()
        .copied()
        .filter(|&entity| displayed_bone_id(world, entity).is_some())
        .collect();
    if !selected.contains(&dragged) {
        return vec![dragged];
    }

    selected.sort_unstable();
    topmost_entities(world, &selected)
}

fn entity_with_ancestors(world: &World, entity: Entity) -> Vec<Entity> {
    let mut entities = vec![entity];
    while let Some(parent) = world.get_component::<Parent>(entities[entities.len() - 1]) {
        entities.push(parent.0);
    }
    entities
}

/// A bone cannot hang under itself or its own subtree: such a drop moves nothing, and a selected bone the
/// new parent hangs under stays where it is while the others move.
fn queue_bone_reparent(world: &mut World, dragged: Entity, new_parent: Entity) {
    let Some(skeleton_id) = displayed_skeleton_id(world) else {
        return;
    };
    let parent = displayed_bone_id(world, new_parent);
    let is_skeleton_root = displayed_skeleton_root(world) == Some(new_parent);
    if parent.is_none() && !is_skeleton_root {
        return;
    }

    let new_parent_with_ancestors = entity_with_ancestors(world, new_parent);
    if new_parent_with_ancestors.contains(&dragged) {
        return;
    }

    let hangs_under_new_parent = |bone_entity: Entity| {
        world
            .get_component::<Parent>(bone_entity)
            .is_some_and(|current| current.0 == new_parent)
    };
    let bones: Vec<BoneId> = dragged_bones(world, dragged)
        .into_iter()
        .filter(|bone_entity| !new_parent_with_ancestors.contains(bone_entity))
        .filter(|&bone_entity| !hangs_under_new_parent(bone_entity))
        .filter_map(|bone_entity| displayed_bone_id(world, bone_entity))
        .collect();
    if bones.is_empty() {
        return;
    }

    world
        .resource_mut::<AssetEditQueue>()
        .push(AssetEditCommand::ReparentBones {
            skeleton_id,
            bones,
            parent,
        });
}

fn dispatch_hierarchy_bone_events(events: &[HierarchyEvent], world: &mut World) {
    for event in events {
        match event {
            HierarchyEvent::SelectBone(bone_id) => {
                crate::ecs::systems::select_bone(world, *bone_id);
            }

            HierarchyEvent::RevealBone(bone_id) => {
                crate::ecs::systems::select_bone(world, *bone_id);
                if let Some(bone_entity) = displayed_bone_entity(world, *bone_id) {
                    hierarchy_reveal_bone(world, bone_entity);
                }
            }

            HierarchyEvent::DeselectBone => deselect_bones(world),

            HierarchyEvent::ReparentBone { bone, new_parent } => {
                queue_bone_reparent(world, *bone, *new_parent);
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
                let bone_id = match displayed_bone_id(world, *entity) {
                    Some(bone_id) => {
                        Some(bone_id).filter(|bone| current_clip_has_track(world, *bone))
                    }
                    None => resolve_selected_mesh_bone(world, assets, *entity),
                };

                if let Some(bone_id) = bone_id {
                    world
                        .resource_mut::<CurveEditorState>()
                        .select_bone(bone_id);
                }
            }

            HierarchyEvent::SelectBone(bone_id) | HierarchyEvent::RevealBone(bone_id) => {
                if current_clip_has_track(world, *bone_id) {
                    world
                        .resource_mut::<CurveEditorState>()
                        .select_bone(*bone_id);
                }
            }

            _ => {}
        }
    }
}

fn current_clip_has_track(world: &World, bone_id: BoneId) -> bool {
    let clip_library = world.resource::<ClipLibrary>();
    let source_id = world.resource::<TimelineState>().current_clip_id;

    source_id
        .and_then(|id| clip_library.get(id))
        .is_some_and(|clip| clip.tracks.contains_key(&bone_id))
}

fn resolve_selected_mesh_bone(
    world: &World,
    assets: &AssetStorage,
    entity: Entity,
) -> Option<BoneId> {
    let clip_library = world.resource::<ClipLibrary>();
    let source_id = world.resource::<TimelineState>().current_clip_id;

    resolve_mesh_bone_id(world, entity, assets, &clip_library, source_id)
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
    use crate::ecs::world::Name;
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

    fn removed_bones(world: &World) -> Vec<BoneId> {
        world
            .resource_mut::<AssetEditQueue>()
            .take()
            .into_iter()
            .flat_map(|command| match command {
                AssetEditCommand::RemoveBones {
                    skeleton_id: SKELETON,
                    bones,
                } => bones,
                _ => Vec::new(),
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

        assert_eq!(removed_bones(&world), vec![0, 2]);
        assert!(world.resource_mut::<EntityRemovalQueue>().take().is_empty());
    }

    fn spawn_skeleton_root(world: &mut World, root_bones: &[Entity]) -> Entity {
        use crate::ecs::component::{SkeletonBoneTable, SkeletonBones};

        let owner = world.spawn();
        let root = world.spawn();
        for &bone in root_bones {
            world.insert_component(bone, Parent(root));
            world.add_child(root, bone);
        }
        world.insert_component(
            owner,
            SkeletonBones {
                tables: vec![SkeletonBoneTable {
                    skeleton_id: SKELETON,
                    root,
                    entities: Vec::new(),
                }],
            },
        );
        root
    }

    fn reparented_bones(world: &World) -> Vec<(Vec<BoneId>, Option<BoneId>)> {
        world
            .resource_mut::<AssetEditQueue>()
            .take()
            .into_iter()
            .filter_map(|command| match command {
                AssetEditCommand::ReparentBones {
                    skeleton_id: SKELETON,
                    bones,
                    parent,
                } => Some((bones, parent)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn dragging_a_selected_bone_moves_every_topmost_selected_bone() {
        let mut world = world_with_queues();
        let arm = spawn_bone(&mut world, "Arm", 0, None);
        let hand = spawn_bone(&mut world, "Hand", 1, Some(arm));
        let leg = spawn_bone(&mut world, "Leg", 2, None);
        let spine = spawn_bone(&mut world, "Spine", 3, None);
        {
            let mut state = world.resource_mut::<HierarchyState>();
            hierarchy_select(&mut state, arm);
            hierarchy_toggle_selection(&mut state, hand);
            hierarchy_toggle_selection(&mut state, leg);
        }

        queue_bone_reparent(&mut world, arm, spine);

        assert_eq!(reparented_bones(&world), vec![(vec![0, 2], Some(3))]);
    }

    #[test]
    fn dragging_a_bone_onto_the_skeleton_root_makes_it_a_root_bone() {
        let mut world = world_with_queues();
        let arm = spawn_bone(&mut world, "Arm", 0, None);
        let hand = spawn_bone(&mut world, "Hand", 1, Some(arm));
        let root = spawn_skeleton_root(&mut world, &[arm]);

        queue_bone_reparent(&mut world, hand, root);
        queue_bone_reparent(&mut world, arm, root);

        assert_eq!(reparented_bones(&world), vec![(vec![1], None)]);
    }

    #[test]
    fn dragging_a_bone_onto_its_parent_or_a_non_bone_entity_does_nothing() {
        let mut world = world_with_queues();
        let arm = spawn_bone(&mut world, "Arm", 0, None);
        let hand = spawn_bone(&mut world, "Hand", 1, Some(arm));
        let mesh = world.spawn();
        world.insert_component(mesh, Name("Mesh".to_string()));

        queue_bone_reparent(&mut world, hand, arm);
        queue_bone_reparent(&mut world, hand, mesh);

        assert!(reparented_bones(&world).is_empty());
    }

    #[test]
    fn dragging_onto_a_selected_bone_moves_the_other_selected_bones_under_it() {
        let mut world = world_with_queues();
        let arm = spawn_bone(&mut world, "Arm", 0, None);
        let leg = spawn_bone(&mut world, "Leg", 1, None);
        let foot = spawn_bone(&mut world, "Foot", 2, Some(leg));
        {
            let mut state = world.resource_mut::<HierarchyState>();
            hierarchy_select(&mut state, arm);
            hierarchy_toggle_selection(&mut state, leg);
        }

        queue_bone_reparent(&mut world, arm, leg);
        queue_bone_reparent(&mut world, arm, foot);

        assert_eq!(
            reparented_bones(&world),
            vec![(vec![0], Some(1)), (vec![0], Some(2))]
        );
    }

    #[test]
    fn dragging_a_bone_onto_itself_or_its_own_subtree_does_nothing() {
        let mut world = world_with_queues();
        let arm = spawn_bone(&mut world, "Arm", 0, None);
        let hand = spawn_bone(&mut world, "Hand", 1, Some(arm));
        let leg = spawn_bone(&mut world, "Leg", 2, None);
        {
            let mut state = world.resource_mut::<HierarchyState>();
            hierarchy_select(&mut state, arm);
            hierarchy_toggle_selection(&mut state, leg);
        }

        queue_bone_reparent(&mut world, arm, arm);
        queue_bone_reparent(&mut world, arm, hand);

        assert!(reparented_bones(&world).is_empty());
    }

    #[test]
    fn deleting_a_structure_locked_entity_without_an_edit_leaves_it_alone() {
        let mut world = world_with_queues();
        let arm = spawn_bone(&mut world, "Arm", 0, None);
        let skeleton_root = spawn_skeleton_root(&mut world, &[arm]);
        world.insert_component(skeleton_root, StructureLocked);
        let prop = world.spawn();
        {
            let mut state = world.resource_mut::<HierarchyState>();
            hierarchy_select(&mut state, skeleton_root);
            hierarchy_toggle_selection(&mut state, prop);
        }

        delete_selected_entities(&mut world);

        assert!(removed_bones(&world).is_empty());
        let removals = world.resource_mut::<EntityRemovalQueue>().take();
        let [EntityRemovalCommand::DeleteEntities { entities }] = removals.as_slice() else {
            panic!("expected one removal, got {removals:?}");
        };
        assert_eq!(entities, &vec![prop]);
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
        assert!(removed_bones(&world).is_empty());
        assert_eq!(world.resource::<HierarchyState>().selected_entity, None);
    }

    #[test]
    fn rotating_a_bone_from_the_inspector_leaves_a_pending_edit() {
        use crate::ecs::component::PendingTransformEdit;
        use crate::ecs::world::Transform;

        let mut world = world_with_queues();
        let bone = spawn_bone(&mut world, "Arm", 0, None);
        world.insert_component(
            bone,
            Transform {
                translation: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                scale: Vec3::ONE,
            },
        );

        let new_rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        dispatch_hierarchy_entity_events(
            &[HierarchyEvent::SetEntityRotation(bone, new_rotation)],
            &mut world,
        );

        assert!(
            world.has_component::<PendingTransformEdit>(bone),
            "expected PendingTransformEdit on the bone"
        );
        let transform = world.get_component::<Transform>(bone).unwrap();
        assert_eq!(
            transform.rotation,
            Quat::IDENTITY,
            "Transform.rotation must keep its old value"
        );
    }
}
