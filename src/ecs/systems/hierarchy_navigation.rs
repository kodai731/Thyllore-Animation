use crate::ecs::component::EditorDisplay;
use crate::ecs::resource::HierarchyState;
use crate::ecs::systems::{
    collapse_entity, collapse_or_ascend, expand_entity, expand_or_descend,
    find_children_shown_in_hierarchy, hierarchy_select, move_row, query_hierarchy_tree,
    sibling_rows, type_ahead_row, HierarchyEntry, TreeMove, TreeRow, TreeStep,
};
use crate::ecs::world::{Entity, World};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TreeNavigation {
    Move(TreeMove),
    Extend(TreeMove),
    ExpandOrDescend,
    CollapseOrAscend,
    ExpandRecursive,
    CollapseRecursive,
    ExpandSiblings,
    SelectAllVisible,
    TypeAhead { character: char, now_seconds: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubtreeExpansion {
    Expand,
    Collapse,
}

/// Applies the navigation to the rows of the shown tab and returns the entity it made active.
pub fn navigate_hierarchy(
    world: &mut World,
    navigation: TreeNavigation,
    page_rows: usize,
) -> Option<Entity> {
    let selection = navigate_rows(world, navigation, page_rows);

    if selection.is_some() {
        world.resource_mut::<HierarchyState>().scroll_to_selected = true;
    }
    selection
}

fn navigate_rows(
    world: &mut World,
    navigation: TreeNavigation,
    page_rows: usize,
) -> Option<Entity> {
    let entries = {
        let state = world.resource::<HierarchyState>();
        query_hierarchy_tree(world, &state)
    };
    let rows: Vec<TreeRow> = entries.iter().map(entity_tree_row).collect();
    let current = {
        let state = world.resource::<HierarchyState>();
        state
            .selected_entity
            .and_then(|entity| entries.iter().position(|entry| entry.entity == entity))
    };

    match navigation {
        TreeNavigation::Move(tree_move) => move_row(&rows, current, tree_move, page_rows)
            .map(|index| select_entity_row(world, &entries, index)),
        TreeNavigation::Extend(tree_move) => move_row(&rows, current, tree_move, page_rows)
            .map(|index| extend_entity_selection(world, &entries, current, index)),
        TreeNavigation::ExpandOrDescend => current
            .and_then(|index| expand_or_descend(&rows, index))
            .and_then(|step| apply_entity_step(world, &entries, step)),
        TreeNavigation::CollapseOrAscend => current
            .and_then(|index| collapse_or_ascend(&rows, index))
            .and_then(|step| apply_entity_step(world, &entries, step)),
        TreeNavigation::ExpandRecursive => {
            if let Some(index) = current {
                set_subtree_expanded(world, entries[index].entity, SubtreeExpansion::Expand);
            }
            None
        }
        TreeNavigation::CollapseRecursive => {
            if let Some(index) = current {
                set_subtree_expanded(world, entries[index].entity, SubtreeExpansion::Collapse);
            }
            None
        }
        TreeNavigation::ExpandSiblings => {
            if let Some(index) = current {
                for sibling in sibling_rows(&rows, index) {
                    if rows[sibling].has_children {
                        expand_entity(world, entries[sibling].entity);
                    }
                }
            }
            None
        }
        TreeNavigation::SelectAllVisible => select_all_entities(world, &entries),
        TreeNavigation::TypeAhead {
            character,
            now_seconds,
        } => {
            let prefix = {
                let mut state = world.resource_mut::<HierarchyState>();
                state.type_ahead.push(character, now_seconds).to_string()
            };
            type_ahead_row(
                entries.iter().map(|entry| entry.name.as_str()),
                current,
                &prefix,
            )
            .map(|index| select_entity_row(world, &entries, index))
        }
    }
}

fn entity_tree_row(entry: &HierarchyEntry) -> TreeRow {
    TreeRow {
        depth: entry.depth,
        has_children: entry.has_children,
        expanded: entry.expanded,
    }
}

fn select_entity_row(world: &World, entries: &[HierarchyEntry], index: usize) -> Entity {
    let entity = entries[index].entity;
    let mut state = world.resource_mut::<HierarchyState>();
    hierarchy_select(&mut state, entity);
    entity
}

fn extend_entity_selection(
    world: &World,
    entries: &[HierarchyEntry],
    current: Option<usize>,
    target: usize,
) -> Entity {
    let mut state = world.resource_mut::<HierarchyState>();
    let anchor = state
        .selection_anchor
        .and_then(|anchor| entries.iter().position(|entry| entry.entity == anchor))
        .or(current)
        .unwrap_or(target);

    let (low, high) = (anchor.min(target), anchor.max(target));
    state.multi_selection = entries[low..=high]
        .iter()
        .map(|entry| entry.entity)
        .collect();
    state.selected_entity = Some(entries[target].entity);
    state.selection_anchor = Some(entries[anchor].entity);
    entries[target].entity
}

fn apply_entity_step(
    world: &mut World,
    entries: &[HierarchyEntry],
    step: TreeStep,
) -> Option<Entity> {
    match step {
        TreeStep::Select(index) => Some(select_entity_row(world, entries, index)),
        TreeStep::Expand(index) => {
            expand_entity(world, entries[index].entity);
            None
        }
        TreeStep::Collapse(index) => {
            collapse_entity(world, entries[index].entity);
            None
        }
    }
}

fn set_subtree_expanded(world: &mut World, root: Entity, expansion: SubtreeExpansion) {
    let expanded = expansion == SubtreeExpansion::Expand;
    let mut pending = vec![root];
    while let Some(entity) = pending.pop() {
        pending.extend(find_children_shown_in_hierarchy(world, entity));
        if let Some(display) = world.get_component_mut::<EditorDisplay>(entity) {
            display.expanded = expanded;
        }
    }
}

fn select_all_entities(world: &World, entries: &[HierarchyEntry]) -> Option<Entity> {
    let first = entries.first()?;
    let mut state = world.resource_mut::<HierarchyState>();
    let active = state
        .selected_entity
        .filter(|entity| entries.iter().any(|entry| entry.entity == *entity))
        .unwrap_or(first.entity);
    state.multi_selection = entries.iter().map(|entry| entry.entity).collect();
    state.selected_entity = Some(active);
    Some(active)
}
