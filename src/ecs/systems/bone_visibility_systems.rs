use std::collections::HashSet;

use crate::ecs::component::{BoneGizmoVisible, SkeletonBones, SpringBoneSetup};
use crate::ecs::resource::{BoneDrawMode, BoneGizmoData};
use crate::ecs::systems::{find_skeleton_owner, BoneHighlight};
use crate::ecs::world::{Entity, Visibility, World};
use thyllore_anim_core::{BoneId, Skeleton, SkeletonId};

fn bone_entities(world: &World, skeleton_id: SkeletonId) -> Vec<Entity> {
    find_skeleton_owner(world, skeleton_id)
        .and_then(|owner| world.get_component::<SkeletonBones>(owner))
        .and_then(|skeleton_bones| skeleton_bones.table(skeleton_id))
        .map(|table| table.entities.clone())
        .unwrap_or_default()
}

/// Writes whether each bone is shown to the `BoneGizmoVisible` of its entity; `is_shown` takes the bone index.
pub fn write_bone_visibility(
    world: &mut World,
    skeleton_id: SkeletonId,
    is_shown: impl Fn(usize) -> bool,
) {
    for (bone_index, entity) in bone_entities(world, skeleton_id).into_iter().enumerate() {
        if let Some(gizmo_visible) = world.get_component_mut::<BoneGizmoVisible>(entity) {
            gizmo_visible.0 = Visibility::from(is_shown(bone_index));
        }
    }
}

/// Whether each bone of the skeleton the bone gizmo displays is shown, by bone index.
pub fn displayed_bone_visibility(world: &World) -> Vec<bool> {
    let Some(skeleton_id) = world
        .get_resource::<BoneGizmoData>()
        .and_then(|bone_gizmo| bone_gizmo.cached_skeleton_id)
    else {
        return Vec::new();
    };

    bone_entities(world, skeleton_id)
        .into_iter()
        .map(|entity| {
            world
                .get_component::<BoneGizmoVisible>(entity)
                .is_none_or(|gizmo_visible| gizmo_visible.0.is_visible())
        })
        .collect()
}

pub fn spring_chain_bone_indices(setup: &SpringBoneSetup) -> HashSet<usize> {
    setup
        .chains
        .iter()
        .flat_map(|chain| chain.joints.iter().map(|joint| joint.bone_id as usize))
        .collect()
}

/// Which bones the draw mode shows, by bone index.
pub fn compute_shown_bones(
    skeleton: &Skeleton,
    mode: BoneDrawMode,
    selection: &BoneHighlight,
    excluded: &HashSet<usize>,
) -> Vec<bool> {
    let in_mode = bones_in_mode(skeleton, mode, selection);

    (0..skeleton.bones.len())
        .map(|index| in_mode.contains(&index) && !excluded.contains(&index))
        .collect()
}

fn bones_in_mode(
    skeleton: &Skeleton,
    mode: BoneDrawMode,
    selection: &BoneHighlight,
) -> HashSet<usize> {
    let selected = &selection.highlighted_bone_indices;
    match mode {
        BoneDrawMode::All => (0..skeleton.bones.len()).collect(),
        BoneDrawMode::None => HashSet::new(),
        BoneDrawMode::Selected => selected.clone(),
        BoneDrawMode::SelectedAndParents => with_ancestors(skeleton, selected),
        BoneDrawMode::SelectedAndChildren => with_descendants(skeleton, selected),
        BoneDrawMode::SelectedWithParentsAndChildren => {
            let mut set = with_ancestors(skeleton, selected);
            set.extend(with_descendants(skeleton, selected));
            set
        }
    }
}

fn with_ancestors(skeleton: &Skeleton, selected: &HashSet<usize>) -> HashSet<usize> {
    let mut set = selected.clone();
    for &index in selected {
        let mut parent = skeleton
            .get_bone(index as BoneId)
            .and_then(|bone| bone.parent_id);
        while let Some(parent_id) = parent {
            set.insert(parent_id as usize);
            parent = skeleton.get_bone(parent_id).and_then(|bone| bone.parent_id);
        }
    }
    set
}

fn with_descendants(skeleton: &Skeleton, selected: &HashSet<usize>) -> HashSet<usize> {
    let mut set = selected.clone();
    for &index in selected {
        for descendant in skeleton.collect_descendants(index as BoneId) {
            set.insert(descendant as usize);
        }
    }
    set
}

#[cfg(test)]
mod tests {
    use super::*;
    use thyllore_anim_core::Bone;

    fn chain_skeleton() -> Skeleton {
        let mut skeleton = Skeleton::default();
        let parents = [None, Some(0), Some(1), Some(1)];
        for (id, parent_id) in parents.iter().enumerate() {
            skeleton.bones.push(Bone {
                id: id as BoneId,
                name: format!("b{id}"),
                parent_id: *parent_id,
                children: Vec::new(),
                ..Bone::default()
            });
        }
        for id in 1..4u32 {
            let parent = skeleton.bones[id as usize].parent_id.expect("child bone");
            skeleton.bones[parent as usize].children.push(id);
        }
        skeleton
    }

    fn selecting(indices: &[usize]) -> BoneHighlight {
        BoneHighlight {
            highlighted_bone_indices: indices.iter().copied().collect(),
            active_bone_index: indices.first().copied(),
        }
    }

    #[test]
    fn all_mode_draws_every_bone_except_excluded() {
        let skeleton = chain_skeleton();
        let excluded = HashSet::from([3]);
        let set = compute_shown_bones(&skeleton, BoneDrawMode::All, &selecting(&[]), &excluded);
        assert_eq!(set, [true, true, true, false]);
    }

    #[test]
    fn selected_and_parents_walks_to_the_root() {
        let skeleton = chain_skeleton();
        let set = compute_shown_bones(
            &skeleton,
            BoneDrawMode::SelectedAndParents,
            &selecting(&[2]),
            &HashSet::new(),
        );
        assert_eq!(set, [true, true, true, false]);
    }

    #[test]
    fn selected_and_children_covers_the_subtree() {
        let skeleton = chain_skeleton();
        let set = compute_shown_bones(
            &skeleton,
            BoneDrawMode::SelectedAndChildren,
            &selecting(&[1]),
            &HashSet::new(),
        );
        assert_eq!(set, [false, true, true, true]);
    }

    #[test]
    fn none_mode_draws_nothing() {
        let skeleton = chain_skeleton();
        let set = compute_shown_bones(
            &skeleton,
            BoneDrawMode::None,
            &selecting(&[1]),
            &HashSet::new(),
        );
        assert!(set.iter().all(|shown| !shown));
    }

    fn spawn_displayed_bones(world: &mut World, bone_count: usize) -> Vec<Entity> {
        use crate::ecs::component::SkeletonBoneTable;

        let owner = world.spawn();
        let root = world.spawn();
        let entities: Vec<Entity> = (0..bone_count)
            .map(|_| {
                let entity = world.spawn();
                world.insert_component(entity, BoneGizmoVisible::default());
                entity
            })
            .collect();
        world.insert_component(
            owner,
            SkeletonBones {
                tables: vec![SkeletonBoneTable {
                    skeleton_id: 0,
                    root,
                    entities: entities.clone(),
                    spare_entities: Vec::new(),
                }],
            },
        );
        let mut bone_gizmo = BoneGizmoData::default();
        bone_gizmo.cached_skeleton_id = Some(0);
        world.insert_resource(bone_gizmo);

        entities
    }

    #[test]
    fn written_visibility_is_the_gizmo_component_of_each_bone_entity() {
        let mut world = World::new();
        let entities = spawn_displayed_bones(&mut world, 3);

        write_bone_visibility(&mut world, 0, |bone_index| bone_index != 1);

        assert_eq!(displayed_bone_visibility(&world), [true, false, true]);
        let hidden = world
            .get_component::<BoneGizmoVisible>(entities[1])
            .unwrap();
        assert!(!hidden.0.is_visible());
    }
}
