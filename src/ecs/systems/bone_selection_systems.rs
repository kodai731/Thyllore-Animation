use std::collections::HashSet;

use crate::ecs::component::{BoneEntity, SkeletonBones};
use crate::ecs::resource::{BoneGizmoData, EntitySelection};
use crate::ecs::systems::{
    find_bone_entity, hierarchy_deselect_all, hierarchy_select, hierarchy_toggle_selection,
};
use crate::ecs::world::{Entity, World};
use thyllore_anim_core::{BoneId, Skeleton, SkeletonId};

/// The bones the bone gizmo marks: the selected bones with their descendants, and the active one.
#[derive(Clone, Debug, Default)]
pub struct BoneHighlight {
    pub highlighted_bone_indices: HashSet<usize>,
    pub active_bone_index: Option<usize>,
}

pub fn displayed_skeleton_id(world: &World) -> Option<SkeletonId> {
    world
        .get_resource::<BoneGizmoData>()
        .and_then(|bone_gizmo| bone_gizmo.cached_skeleton_id)
}

/// The root entity of the skeleton the bone gizmo displays; its root bones hang under it.
pub fn displayed_skeleton_root(world: &World) -> Option<Entity> {
    let skeleton_id = displayed_skeleton_id(world)?;

    world
        .iter_components::<SkeletonBones>()
        .find_map(|(_, skeleton_bones)| skeleton_bones.table(skeleton_id))
        .map(|table| table.root)
}

pub fn displayed_bone_id(world: &World, entity: Entity) -> Option<BoneId> {
    let displayed_skeleton = displayed_skeleton_id(world)?;
    let bone = world.get_component::<BoneEntity>(entity)?;

    (bone.skeleton_id == displayed_skeleton).then_some(bone.bone_id)
}

pub fn displayed_bone_entity(world: &World, bone_id: BoneId) -> Option<Entity> {
    find_bone_entity(world, displayed_skeleton_id(world)?, bone_id)
}

pub fn active_selected_bone(world: &World) -> Option<BoneId> {
    let selected_entity = world.get_resource::<EntitySelection>()?.selected_entity?;

    displayed_bone_id(world, selected_entity)
}

pub fn selected_bones(world: &World) -> Vec<BoneId> {
    let Some(state) = world.get_resource::<EntitySelection>() else {
        return Vec::new();
    };

    let mut bone_ids: Vec<BoneId> = state
        .multi_selection
        .iter()
        .filter_map(|&entity| displayed_bone_id(world, entity))
        .collect();
    bone_ids.sort_unstable();
    bone_ids
}

pub fn bone_highlight(world: &World, skeleton: &Skeleton) -> BoneHighlight {
    let selected = selected_bones(world);
    let descendants = selected
        .iter()
        .flat_map(|&bone_id| skeleton.collect_descendants(bone_id));

    BoneHighlight {
        highlighted_bone_indices: selected
            .iter()
            .copied()
            .chain(descendants)
            .map(|bone_id| bone_id as usize)
            .collect(),
        active_bone_index: active_selected_bone(world).map(|bone_id| bone_id as usize),
    }
}

pub fn select_bone(world: &World, bone_id: BoneId) {
    let Some(bone_entity) = displayed_bone_entity(world, bone_id) else {
        return;
    };

    hierarchy_select(&mut world.resource_mut::<EntitySelection>(), bone_entity);
}

/// Adds the bone to the selection as its active bone, or takes it out when it was selected.
pub fn toggle_bone_selection(world: &World, bone_id: BoneId) {
    let Some(bone_entity) = displayed_bone_entity(world, bone_id) else {
        return;
    };

    let mut state = world.resource_mut::<EntitySelection>();
    hierarchy_toggle_selection(&mut state, bone_entity);
    if state.multi_selection.contains(&bone_entity) {
        state.selected_entity = Some(bone_entity);
    }
}

pub fn deselect_bones(world: &mut World) {
    let selected_bone_entities: Vec<Entity> = world
        .resource::<EntitySelection>()
        .multi_selection
        .iter()
        .copied()
        .filter(|&entity| world.has_component::<BoneEntity>(entity))
        .collect();

    let mut state = world.resource_mut::<EntitySelection>();
    for bone_entity in selected_bone_entities {
        state.multi_selection.remove(&bone_entity);
    }
    if state.multi_selection.is_empty() {
        hierarchy_deselect_all(&mut state);
        return;
    }

    keep_active_entity_selected(&mut state);
}

/// A selection that is not empty has an active entity: one that left the selection hands over to the lowest one.
fn keep_active_entity_selected(state: &mut EntitySelection) {
    let multi_selection = state.multi_selection.clone();
    let still_selected = |entity: &Entity| multi_selection.contains(entity);

    state.selected_entity = state
        .selected_entity
        .filter(still_selected)
        .or_else(|| multi_selection.iter().copied().min());
    state.selection_anchor = state.selection_anchor.filter(still_selected);
}

/// The bone part of the selection, named by bone instead of by entity so that it outlives the bone entities.
#[derive(Clone, Debug, Default, thyllore_history_core::HeldMemory)]
pub struct CarriedBoneSelection {
    active: Option<BoneEntity>,
    anchor: Option<BoneEntity>,
    selected: Vec<BoneEntity>,
}

impl CarriedBoneSelection {
    /// The selection after a renumbering of one skeleton's bones; the bones it removes are dropped.
    pub fn renumbered_in(
        self,
        skeleton_id: SkeletonId,
        renumbered: &impl Fn(BoneId) -> Option<BoneId>,
    ) -> Self {
        let renumber = |bone: BoneEntity| bone.renumbered_in(skeleton_id, renumbered);

        Self {
            active: self.active.and_then(renumber),
            anchor: self.anchor.and_then(renumber),
            selected: self.selected.into_iter().filter_map(renumber).collect(),
        }
    }

    /// The part of the selection on the bones `is_kept` names.
    pub fn of_bones(self, is_kept: &impl Fn(&BoneEntity) -> bool) -> Self {
        Self {
            active: self.active.filter(is_kept),
            anchor: self.anchor.filter(is_kept),
            selected: self.selected.into_iter().filter(is_kept).collect(),
        }
    }
}

pub fn copy_bone_selection(world: &World) -> CarriedBoneSelection {
    let Some(state) = world.get_resource::<EntitySelection>() else {
        return CarriedBoneSelection::default();
    };
    let bone_of = |entity: Entity| world.get_component::<BoneEntity>(entity).cloned();

    CarriedBoneSelection {
        active: state.selected_entity.and_then(bone_of),
        anchor: state.selection_anchor.and_then(bone_of),
        selected: state
            .multi_selection
            .iter()
            .copied()
            .filter_map(bone_of)
            .collect(),
    }
}

pub fn take_bone_selection(world: &mut World) -> CarriedBoneSelection {
    if !world.contains_resource::<EntitySelection>() {
        return CarriedBoneSelection::default();
    }
    let carried = copy_bone_selection(world);

    deselect_bones(world);
    carried
}

pub fn restore_bone_selection(world: &mut World, carried: CarriedBoneSelection) {
    let entity_of = |bone: &BoneEntity| find_bone_entity(world, bone.skeleton_id, bone.bone_id);
    let active = carried.active.as_ref().and_then(entity_of);
    let anchor = carried.anchor.as_ref().and_then(entity_of);
    let selected: Vec<Entity> = carried.selected.iter().filter_map(entity_of).collect();

    let Some(mut state) = world.get_resource_mut::<EntitySelection>() else {
        return;
    };
    state.multi_selection.extend(selected);
    if active.is_some() {
        state.selected_entity = active;
    }
    if anchor.is_some() {
        state.selection_anchor = anchor;
    }
    keep_active_entity_selected(&mut state);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ecs::component::{SkeletonBoneTable, SkeletonBones};
    use crate::ecs::systems::renumber_bone_state;
    use thyllore_anim_core::Bone;

    const SKELETON: SkeletonId = 7;

    fn chain_skeleton(bone_count: u32) -> Skeleton {
        let mut skeleton = Skeleton::new("chain");
        skeleton.id = SKELETON;
        for bone_id in 0..bone_count {
            let mut bone = Bone::default();
            bone.id = bone_id;
            bone.parent_id = bone_id.checked_sub(1);
            if bone_id + 1 < bone_count {
                bone.children = vec![bone_id + 1];
            }
            skeleton.bones.push(bone);
        }
        skeleton
    }

    fn spawn_bone_table(world: &mut World, bone_count: u32) -> Vec<Entity> {
        let owner = world.spawn();
        let root = world.spawn();
        let entities: Vec<Entity> = (0..bone_count)
            .map(|bone_id| {
                let entity = world.spawn();
                world.insert_component(
                    entity,
                    BoneEntity {
                        skeleton_id: SKELETON,
                        bone_id,
                    },
                );
                entity
            })
            .collect();
        world.insert_component(
            owner,
            SkeletonBones {
                tables: vec![SkeletonBoneTable {
                    skeleton_id: SKELETON,
                    root,
                    entities: entities.clone(),
                    spare_entities: Vec::new(),
                }],
            },
        );
        entities
    }

    fn world_with_bones(bone_count: u32) -> (World, Vec<Entity>) {
        let mut world = World::new();
        world.insert_resource(EntitySelection::default());
        let mut bone_gizmo = BoneGizmoData::default();
        bone_gizmo.cached_skeleton_id = Some(SKELETON);
        world.insert_resource(bone_gizmo);
        let entities = spawn_bone_table(&mut world, bone_count);
        (world, entities)
    }

    #[test]
    fn selecting_a_bone_selects_its_entity_only() {
        let (mut world, entities) = world_with_bones(3);

        select_bone(&mut world, 1);

        let state = world.resource::<EntitySelection>();
        assert_eq!(state.selected_entity, Some(entities[1]));
        assert_eq!(state.multi_selection.len(), 1);
        drop(state);
        assert_eq!(active_selected_bone(&world), Some(1));
        assert_eq!(selected_bones(&world), vec![1]);
    }

    #[test]
    fn the_highlight_adds_the_descendants_of_the_selected_bones() {
        let (mut world, _) = world_with_bones(4);
        select_bone(&mut world, 1);

        let highlight = bone_highlight(&world, &chain_skeleton(4));

        assert_eq!(highlight.active_bone_index, Some(1));
        assert_eq!(highlight.highlighted_bone_indices, HashSet::from([1, 2, 3]));
    }

    #[test]
    fn toggling_adds_a_bone_as_the_active_one_and_removes_it_again() {
        let (mut world, entities) = world_with_bones(3);
        select_bone(&mut world, 0);

        toggle_bone_selection(&mut world, 2);
        assert_eq!(active_selected_bone(&world), Some(2));
        assert_eq!(selected_bones(&world), vec![0, 2]);

        toggle_bone_selection(&mut world, 2);
        assert_eq!(selected_bones(&world), vec![0]);
        assert_eq!(
            world.resource::<EntitySelection>().selected_entity,
            Some(entities[0])
        );
    }

    #[test]
    fn deselecting_bones_keeps_the_other_selected_entities() {
        let (mut world, _) = world_with_bones(2);
        let other = world.spawn();
        select_bone(&mut world, 1);
        hierarchy_toggle_selection(&mut world.resource_mut::<EntitySelection>(), other);

        deselect_bones(&mut world);

        let state = world.resource::<EntitySelection>();
        assert_eq!(state.selected_entity, Some(other));
        assert_eq!(state.multi_selection, HashSet::from([other]));
    }

    #[test]
    fn renumbering_another_skeleton_leaves_the_selection() {
        let (mut world, entities) = world_with_bones(4);
        select_bone(&mut world, 1);
        let other_skeleton = SKELETON + 1;

        renumber_bone_state(&mut world, other_skeleton, |_| None);

        let state = world.resource::<EntitySelection>();
        assert_eq!(state.selected_entity, Some(entities[1]));
        assert_eq!(state.multi_selection, HashSet::from([entities[1]]));
    }

    #[test]
    fn renumbering_moves_the_selection_and_drops_removed_bones() {
        let (mut world, entities) = world_with_bones(4);
        select_bone(&mut world, 1);
        toggle_bone_selection(&mut world, 3);

        renumber_bone_state(&mut world, SKELETON, |bone_id| match bone_id {
            1 => None,
            later => Some(later - 1),
        });

        let state = world.resource::<EntitySelection>();
        assert_eq!(state.selected_entity, Some(entities[2]));
        assert_eq!(state.multi_selection, HashSet::from([entities[2]]));
    }

    #[test]
    fn removing_the_active_bone_makes_a_remaining_selected_bone_active() {
        let (mut world, entities) = world_with_bones(4);
        select_bone(&mut world, 1);
        toggle_bone_selection(&mut world, 3);

        renumber_bone_state(&mut world, SKELETON, |bone_id| {
            (bone_id != 3).then_some(bone_id)
        });

        let state = world.resource::<EntitySelection>();
        assert_eq!(state.selected_entity, Some(entities[1]));
        assert_eq!(state.multi_selection, HashSet::from([entities[1]]));
    }
}
