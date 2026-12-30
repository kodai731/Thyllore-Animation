//! Resolves the object name a user spoke to a concrete `Entity`.
//!
//! The helm never sees `Entity` ids — it cannot know them — so every
//! object argument arrives as a name and is resolved here by deterministic
//! logic. Ambiguity is reported rather than guessed: acting on the wrong object
//! is worse than asking.

use crate::ecs::component::StructureLocked;
use crate::ecs::world::{Entity, Name, Parent, World};
use crate::helm::components::route::Route;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameResolution {
    Resolved(Entity),
    NotFound,
    Ambiguous(Vec<Entity>),
}

/// How much of an entity's name the requested name must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameMatch {
    WholeOrPart,
    Whole,
}

pub fn resolve_entity_by_name(world: &World, requested: &str) -> NameResolution {
    resolve_named_entity(world, requested, NameMatch::WholeOrPart, |_| true)
}

/// Resolves a candidate whose whole name is the requested one, whatever its letter case: an entity
/// outside `candidates` never makes the name ambiguous, and a candidate that only contains the name is not it.
pub fn resolve_entity_by_whole_name_among(
    world: &World,
    requested: &str,
    candidates: &[Entity],
) -> NameResolution {
    resolve_named_entity(world, requested, NameMatch::Whole, |entity| {
        candidates.contains(&entity)
    })
}

fn resolve_named_entity(
    world: &World,
    requested: &str,
    name_match: NameMatch,
    is_candidate: impl Fn(Entity) -> bool,
) -> NameResolution {
    let query = requested.trim();
    if query.is_empty() {
        return NameResolution::NotFound;
    }

    let named: Vec<(Entity, String)> = world
        .iter_components::<Name>()
        .filter(|(entity, _)| is_candidate(*entity))
        .map(|(entity, name)| (entity, name.0.clone()))
        .collect();

    let exact = collect_matches(&named, |name| name == query);
    if !exact.is_empty() {
        return classify(exact);
    }

    let lowered = query.to_lowercase();
    let case_insensitive = collect_matches(&named, |name| name.to_lowercase() == lowered);
    if !case_insensitive.is_empty() {
        return classify(case_insensitive);
    }

    match name_match {
        NameMatch::Whole => NameResolution::NotFound,
        NameMatch::WholeOrPart => classify(collect_matches(&named, |name| {
            name.to_lowercase().contains(&lowered)
        })),
    }
}

fn collect_matches(named: &[(Entity, String)], predicate: impl Fn(&str) -> bool) -> Vec<Entity> {
    let mut matches: Vec<Entity> = named
        .iter()
        .filter(|(_, name)| predicate(name))
        .map(|(entity, _)| *entity)
        .collect();
    matches.sort_unstable();
    matches
}

fn classify(matches: Vec<Entity>) -> NameResolution {
    match matches.len() {
        0 => NameResolution::NotFound,
        1 => NameResolution::Resolved(matches[0]),
        _ => NameResolution::Ambiguous(matches),
    }
}

pub fn read_entity_name(world: &World, entity: Entity) -> Option<String> {
    world
        .get_component::<Name>(entity)
        .map(|name| name.0.clone())
}

/// The names the object slot of `route` is filled from.
pub fn list_object_slot_names(world: &World, route: Route) -> Vec<String> {
    if matches!(route, Route::DeleteObject) {
        return list_removable_entity_names(world);
    }
    list_entity_names(world)
}

/// The named entities a removal can take: every one whose existence does not mirror an asset's structure,
/// except one named like an entity it hangs under, which is spoken of through that entity.
pub fn find_removable_entities(world: &World) -> Vec<Entity> {
    world
        .iter_components::<Name>()
        .filter(|(entity, _)| !world.has_component::<StructureLocked>(*entity))
        .filter(|(entity, name)| !is_named_like_a_removable_ancestor(world, *entity, &name.0))
        .map(|(entity, _)| entity)
        .collect()
}

fn is_named_like_a_removable_ancestor(world: &World, entity: Entity, name: &str) -> bool {
    let lowered_name = name.to_lowercase();
    let mut ancestor = world.get_component::<Parent>(entity).map(|parent| parent.0);

    while let Some(current) = ancestor {
        let is_same_name = world
            .get_component::<Name>(current)
            .is_some_and(|ancestor_name| ancestor_name.0.to_lowercase() == lowered_name);
        if is_same_name && !world.has_component::<StructureLocked>(current) {
            return true;
        }
        ancestor = world
            .get_component::<Parent>(current)
            .map(|parent| parent.0);
    }

    false
}

/// One name per removable entity, so two such entities of one name stay two candidates.
fn list_removable_entity_names(world: &World) -> Vec<String> {
    let mut names: Vec<String> = find_removable_entities(world)
        .into_iter()
        .filter_map(|entity| read_entity_name(world, entity))
        .collect();
    names.sort();
    names
}

pub fn list_entity_names(world: &World) -> Vec<String> {
    let mut names: Vec<String> = world
        .iter_components::<Name>()
        .map(|(_, name)| name.0.clone())
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spawn_named(world: &mut World, name: &str) -> Entity {
        let entity = world.spawn();
        world.insert_component(entity, Name(name.to_string()));
        entity
    }

    #[test]
    fn resolves_an_exact_name() {
        let mut world = World::new();
        spawn_named(&mut world, "Camera01");
        let hero = spawn_named(&mut world, "Hero");

        assert_eq!(
            resolve_entity_by_name(&world, "Hero"),
            NameResolution::Resolved(hero)
        );
    }

    #[test]
    fn resolves_ignoring_case_when_no_exact_match_exists() {
        let mut world = World::new();
        let hero = spawn_named(&mut world, "Hero");

        assert_eq!(
            resolve_entity_by_name(&world, "hero"),
            NameResolution::Resolved(hero)
        );
    }

    #[test]
    fn an_exact_match_wins_over_a_case_insensitive_one() {
        let mut world = World::new();
        let lower = spawn_named(&mut world, "hero");
        spawn_named(&mut world, "Hero");

        assert_eq!(
            resolve_entity_by_name(&world, "hero"),
            NameResolution::Resolved(lower)
        );
    }

    #[test]
    fn resolves_a_unique_substring() {
        let mut world = World::new();
        let floor = spawn_named(&mut world, "Floor_Ground");
        spawn_named(&mut world, "Hero");

        assert_eq!(
            resolve_entity_by_name(&world, "floor"),
            NameResolution::Resolved(floor)
        );
    }

    #[test]
    fn an_exact_match_wins_over_a_substring_match() {
        let mut world = World::new();
        spawn_named(&mut world, "Cube_Large");
        let cube = spawn_named(&mut world, "Cube");

        assert_eq!(
            resolve_entity_by_name(&world, "Cube"),
            NameResolution::Resolved(cube)
        );
    }

    #[test]
    fn reports_ambiguity_instead_of_guessing() {
        let mut world = World::new();
        let first = spawn_named(&mut world, "Light01");
        let second = spawn_named(&mut world, "Light02");

        assert_eq!(
            resolve_entity_by_name(&world, "light"),
            NameResolution::Ambiguous(vec![first, second])
        );
    }

    #[test]
    fn reports_ambiguity_for_duplicate_exact_names() {
        let mut world = World::new();
        let first = spawn_named(&mut world, "Cube");
        let second = spawn_named(&mut world, "Cube");

        assert_eq!(
            resolve_entity_by_name(&world, "Cube"),
            NameResolution::Ambiguous(vec![first, second])
        );
    }

    #[test]
    fn reports_not_found_for_an_unknown_name() {
        let mut world = World::new();
        spawn_named(&mut world, "Hero");

        assert_eq!(
            resolve_entity_by_name(&world, "Dragon"),
            NameResolution::NotFound
        );
    }

    #[test]
    fn reports_not_found_for_a_blank_name() {
        let mut world = World::new();
        spawn_named(&mut world, "Hero");

        assert_eq!(
            resolve_entity_by_name(&world, "   "),
            NameResolution::NotFound
        );
    }

    #[test]
    fn reports_not_found_in_an_empty_scene() {
        let world = World::new();
        assert_eq!(
            resolve_entity_by_name(&world, "Hero"),
            NameResolution::NotFound
        );
    }

    #[test]
    fn surrounding_whitespace_does_not_affect_resolution() {
        let mut world = World::new();
        let hero = spawn_named(&mut world, "Hero");

        assert_eq!(
            resolve_entity_by_name(&world, "  Hero  "),
            NameResolution::Resolved(hero)
        );
    }

    #[test]
    fn lists_every_name_in_sorted_order() {
        let mut world = World::new();
        spawn_named(&mut world, "Hero");
        spawn_named(&mut world, "Camera01");

        assert_eq!(list_entity_names(&world), vec!["Camera01", "Hero"]);
    }

    #[test]
    fn the_object_slot_of_a_removal_leaves_out_the_entities_that_mirror_an_asset() {
        let mut world = World::new();
        spawn_named(&mut world, "Hero");
        spawn_named(&mut world, "Hero Sword");
        let bone = spawn_named(&mut world, "Hips");
        world.insert_component(bone, StructureLocked);

        assert_eq!(
            list_object_slot_names(&world, Route::DeleteObject),
            vec!["Hero", "Hero Sword"]
        );
        assert_eq!(
            list_object_slot_names(&world, Route::SelectObject),
            vec!["Hero", "Hero Sword", "Hips"]
        );
    }

    #[test]
    fn a_removal_names_a_model_through_its_root_when_a_mesh_under_it_has_the_same_name() {
        let mut world = World::new();
        let model = spawn_named(&mut world, "Body");
        let mesh = spawn_named(&mut world, "body");
        world.insert_component(mesh, Parent(model));
        let other_mesh = spawn_named(&mut world, "Hair");
        world.insert_component(other_mesh, Parent(model));

        assert_eq!(find_removable_entities(&world), vec![model, other_mesh]);
        assert_eq!(
            list_object_slot_names(&world, Route::DeleteObject),
            vec!["Body", "Hair"]
        );
    }
}
