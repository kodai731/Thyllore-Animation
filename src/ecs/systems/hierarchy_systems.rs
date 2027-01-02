use crate::ecs::component::{BoneEntity, EditorDisplay, EntityIcon, SkeletonBones};
use crate::ecs::resource::{EntitySelection, HierarchyDisplayMode, HierarchyState};
use crate::ecs::world::{Children, Entity, Name, Parent, World};

#[derive(Clone, Debug)]
pub struct HierarchyEntry {
    pub entity: Entity,
    pub name: String,
    pub icon: EntityIcon,
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct SkeletonSummary {
    pub root: Entity,
    pub name: String,
    pub bone_count: usize,
}

fn find_skeleton_roots(world: &World) -> Vec<Entity> {
    let mut owners: Vec<(Entity, Vec<Entity>)> = world
        .iter_components::<SkeletonBones>()
        .map(|(owner, skeleton_bones)| (owner, skeleton_roots_of(skeleton_bones)))
        .collect();
    owners.sort_unstable_by_key(|(owner, _)| *owner);

    owners.into_iter().flat_map(|(_, roots)| roots).collect()
}

fn skeleton_roots_of(skeleton_bones: &SkeletonBones) -> Vec<Entity> {
    skeleton_bones
        .tables
        .iter()
        .map(|table| table.root)
        .collect()
}

pub fn query_skeleton_summaries(world: &World) -> Vec<SkeletonSummary> {
    let mut owners: Vec<(Entity, &SkeletonBones)> =
        world.iter_components::<SkeletonBones>().collect();
    owners.sort_unstable_by_key(|(owner, _)| *owner);

    owners
        .into_iter()
        .flat_map(|(_, skeleton_bones)| skeleton_bones.tables.iter())
        .map(|table| SkeletonSummary {
            root: table.root,
            name: world
                .get_component::<Name>(table.root)
                .map(|name| name.0.clone())
                .unwrap_or_default(),
            bone_count: table.entities.len(),
        })
        .collect()
}

fn find_hierarchy_roots(world: &World, display_mode: HierarchyDisplayMode) -> Vec<Entity> {
    match display_mode {
        HierarchyDisplayMode::Entities => world.get_root_entities(),
        HierarchyDisplayMode::Bones => find_skeleton_roots(world)
            .into_iter()
            .flat_map(|skeleton_root| find_children_shown_in_hierarchy(world, skeleton_root))
            .collect(),
    }
}

pub fn query_hierarchy_tree(world: &World) -> Vec<HierarchyEntry> {
    let state = world.resource::<HierarchyState>();
    let selection = world.resource::<EntitySelection>();
    let mut entries = Vec::new();

    for entity in find_hierarchy_roots(world, state.display_mode) {
        collect_hierarchy_entries(world, &selection, entity, 0, &mut entries);
    }

    if !state.search_filter.is_empty() {
        let filter_lower = state.search_filter.to_lowercase();
        entries.retain(|entry| entry.name.to_lowercase().contains(&filter_lower));
    }

    entries
}

fn collect_hierarchy_entries(
    world: &World,
    selection: &EntitySelection,
    entity: Entity,
    depth: usize,
    entries: &mut Vec<HierarchyEntry>,
) {
    let name = world
        .get_component::<Name>(entity)
        .map(|n| n.0.clone())
        .unwrap_or_else(|| format!("Entity {}", entity));

    let editor_display = world.get_component::<EditorDisplay>(entity);
    let icon = editor_display
        .map(|ed| ed.icon)
        .unwrap_or(EntityIcon::Empty);

    let expanded = editor_display.map(|ed| ed.expanded).unwrap_or(false);

    let shown_children = find_children_shown_in_hierarchy(world, entity);
    let has_children = !shown_children.is_empty();

    let selected = hierarchy_is_selected(selection, entity);

    entries.push(HierarchyEntry {
        entity,
        name,
        icon,
        depth,
        has_children,
        expanded,
        selected,
    });

    if expanded {
        for child in shown_children {
            collect_hierarchy_entries(world, selection, child, depth + 1, entries);
        }
    }
}

/// The children that get a row under `entity`: all of them except the skeleton roots, whose bones are the Bones tree.
pub fn find_children_shown_in_hierarchy(world: &World, entity: Entity) -> Vec<Entity> {
    let Some(children) = world.get_component::<Children>(entity) else {
        return Vec::new();
    };
    let skeleton_roots = world
        .get_component::<SkeletonBones>(entity)
        .map(skeleton_roots_of)
        .unwrap_or_default();

    children
        .0
        .iter()
        .copied()
        .filter(|child| !skeleton_roots.contains(child))
        .collect()
}

pub fn toggle_entity_expand(world: &mut World, entity: Entity) {
    if let Some(editor_display) = world.get_component_mut::<EditorDisplay>(entity) {
        editor_display.expanded = !editor_display.expanded;
    }
}

pub fn expand_entity(world: &mut World, entity: Entity) {
    if let Some(editor_display) = world.get_component_mut::<EditorDisplay>(entity) {
        editor_display.expanded = true;
    }
}

pub fn collapse_entity(world: &mut World, entity: Entity) {
    if let Some(editor_display) = world.get_component_mut::<EditorDisplay>(entity) {
        editor_display.expanded = false;
    }
}

pub fn hierarchy_select(state: &mut EntitySelection, entity: Entity) {
    state.selected_entity = Some(entity);
    state.selection_anchor = Some(entity);
    state.multi_selection.clear();
    state.multi_selection.insert(entity);
}

pub fn hierarchy_reveal_entity(world: &mut World, entity: Entity) {
    let mut ancestor = world.get_component::<Parent>(entity).map(|parent| parent.0);
    while let Some(current) = ancestor {
        expand_entity(world, current);
        ancestor = world
            .get_component::<Parent>(current)
            .map(|parent| parent.0);
    }

    world.resource_mut::<HierarchyState>().scroll_to_selected = true;
}

pub fn hierarchy_deselect_all(state: &mut EntitySelection) {
    state.selected_entity = None;
    state.selection_anchor = None;
    state.multi_selection.clear();
}

pub fn hierarchy_toggle_selection(state: &mut EntitySelection, entity: Entity) {
    if state.multi_selection.contains(&entity) {
        state.multi_selection.remove(&entity);
        if state.selected_entity == Some(entity) {
            state.selected_entity = state.multi_selection.iter().next().copied();
        }
    } else {
        state.multi_selection.insert(entity);
        state.selection_anchor = Some(entity);
        if state.selected_entity.is_none() {
            state.selected_entity = Some(entity);
        }
    }
}

pub fn hierarchy_is_selected(state: &EntitySelection, entity: Entity) -> bool {
    state.multi_selection.contains(&entity)
}

/// Switches the hierarchy to its Bones tab, opens every ancestor bone and scrolls to the selection.
pub fn hierarchy_reveal_bone(world: &mut World, bone_entity: Entity) {
    let parent_bone = |world: &World, entity: Entity| {
        world
            .get_component::<Parent>(entity)
            .map(|parent| parent.0)
            .filter(|parent| world.has_component::<BoneEntity>(*parent))
    };

    let mut ancestor = parent_bone(world, bone_entity);
    while let Some(current) = ancestor {
        expand_entity(world, current);
        ancestor = parent_bone(world, current);
    }

    let mut state = world.resource_mut::<HierarchyState>();
    state.display_mode = HierarchyDisplayMode::Bones;
    state.scroll_to_selected = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_world_with_nested_entities() -> (World, Entity, Entity, Entity) {
        let mut world = World::new();
        let root = world
            .entity()
            .with_name("root")
            .with_global_transform()
            .with_editor_display(EntityIcon::Empty, false)
            .build();
        let middle = world
            .entity()
            .with_name("middle")
            .with_parent(root)
            .with_editor_display(EntityIcon::Empty, false)
            .build();
        let leaf = world
            .entity()
            .with_name("leaf")
            .with_parent(middle)
            .with_editor_display(EntityIcon::Empty, false)
            .build();
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntitySelection::default());
        (world, root, middle, leaf)
    }

    #[test]
    fn reveal_entity_expands_every_ancestor_and_requests_scroll() {
        let (mut world, root, middle, leaf) = create_world_with_nested_entities();

        hierarchy_select(&mut world.resource_mut::<EntitySelection>(), leaf);
        hierarchy_reveal_entity(&mut world, leaf);

        let rows = query_hierarchy_tree(&world);
        let visible: Vec<Entity> = rows.iter().map(|row| row.entity).collect();
        assert_eq!(visible, vec![root, middle, leaf]);
        assert!(rows[2].selected);
        assert!(world.resource::<HierarchyState>().scroll_to_selected);
    }

    #[test]
    fn reveal_entity_leaves_the_selected_entity_itself_collapsed() {
        let (mut world, _, middle, leaf) = create_world_with_nested_entities();

        hierarchy_reveal_entity(&mut world, middle);

        let rows = query_hierarchy_tree(&world);
        assert!(rows.iter().all(|row| row.entity != leaf));
    }

    fn spawn_model_with_bone_chain(world: &mut World) -> (Entity, Entity, Vec<Entity>) {
        let model = world
            .entity()
            .with_name("model")
            .with_global_transform()
            .with_editor_display(EntityIcon::Model, true)
            .build();
        let mesh = world
            .entity()
            .with_name("mesh")
            .with_parent(model)
            .with_editor_display(EntityIcon::Mesh, false)
            .build();

        let skeleton_root = world.entity().with_name("rig").with_parent(model).build();
        let mut bones: Vec<Entity> = Vec::new();
        for bone_id in 0..3u32 {
            let parent = bones.last().copied().unwrap_or(skeleton_root);
            let bone = world
                .entity()
                .with_name(&format!("bone_{bone_id}"))
                .with_parent(parent)
                .build();
            world.insert_component(
                bone,
                BoneEntity {
                    skeleton_id: 0,
                    bone_id,
                },
            );
            world.insert_component(bone, EditorDisplay::default());
            bones.push(bone);
        }
        world.insert_component(
            model,
            SkeletonBones {
                tables: vec![crate::ecs::component::SkeletonBoneTable {
                    skeleton_id: 0,
                    root: skeleton_root,
                    entities: bones.clone(),
                    spare_entities: Vec::new(),
                }],
            },
        );
        world.insert_resource(HierarchyState::default());
        world.insert_resource(EntitySelection::default());

        (model, mesh, bones)
    }

    fn visible_rows(world: &World) -> Vec<Entity> {
        query_hierarchy_tree(world)
            .iter()
            .map(|row| row.entity)
            .collect()
    }

    #[test]
    fn entities_tab_shows_a_model_without_its_skeleton() {
        let mut world = World::new();
        let (model, mesh, _) = spawn_model_with_bone_chain(&mut world);

        assert_eq!(visible_rows(&world), vec![model, mesh]);
    }

    #[test]
    fn bones_tab_shows_the_root_bones_and_the_children_of_expanded_bones() {
        let mut world = World::new();
        let (_, _, bones) = spawn_model_with_bone_chain(&mut world);
        world.resource_mut::<HierarchyState>().display_mode = HierarchyDisplayMode::Bones;

        assert_eq!(visible_rows(&world), vec![bones[0]]);

        expand_entity(&mut world, bones[0]);

        assert_eq!(visible_rows(&world), vec![bones[0], bones[1]]);
        let summaries = query_skeleton_summaries(&world);
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].name, "rig");
        assert_eq!(summaries[0].bone_count, 3);
    }

    #[test]
    fn reveal_bone_opens_the_ancestor_bones_only_and_switches_to_the_bones_tab() {
        let mut world = World::new();
        let (model, _, bones) = spawn_model_with_bone_chain(&mut world);
        collapse_entity(&mut world, model);

        hierarchy_reveal_bone(&mut world, bones[2]);

        assert_eq!(visible_rows(&world), bones);
        let expanded = |entity| {
            world
                .get_component::<EditorDisplay>(entity)
                .unwrap()
                .expanded
        };
        assert!(!expanded(model));
        assert!(!expanded(bones[2]));
        assert!(world.resource::<HierarchyState>().scroll_to_selected);
    }
}
