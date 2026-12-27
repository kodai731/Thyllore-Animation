//! Resolves the object name a user spoke to a concrete `Entity`.
//!
//! The helm never sees `Entity` ids — it cannot know them — so every
//! object argument arrives as a name and is resolved here by deterministic
//! logic. Ambiguity is reported rather than guessed: acting on the wrong object
//! is worse than asking.

use crate::ecs::world::{Entity, Name, World};
use crate::helm::components::route::Route;
use crate::scene::find_scene_owner_entities;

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

/// Resolves an entity whose whole name is the requested one, whatever its letter case.
pub fn resolve_entity_by_whole_name(world: &World, requested: &str) -> NameResolution {
    resolve_named_entity(world, requested, NameMatch::Whole, |_| true)
}

/// Like `resolve_entity_by_whole_name`, among `candidates` only: an entity outside them never makes
/// the name ambiguous, and a candidate that only contains the name is not it.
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
        return list_scene_held_entity_names(world);
    }
    list_entity_names(world)
}

/// The names a removal can mean: one per entity the scene holds, so two such entities of one name
/// stay two candidates.
fn list_scene_held_entity_names(world: &World) -> Vec<String> {
    let mut names: Vec<String> = find_scene_owner_entities(world)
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
    fn the_object_slot_of_a_removal_is_filled_from_scene_held_entities_only() {
        let mut world = crate::scene::world_with_scene_hooks();
        spawn_named(&mut world, "Hero");
        for _ in 0..2 {
            crate::hooks::scene::spawn_scene_owner(
                &mut world,
                "Hero",
                crate::scene::test_support::ProbeOwner::default(),
            );
        }
        spawn_named(&mut world, "Floor");

        assert_eq!(
            list_object_slot_names(&world, Route::DeleteObject),
            vec!["Hero", "Hero"]
        );
        assert_eq!(
            list_object_slot_names(&world, Route::SelectObject),
            vec!["Floor", "Hero", "Hero", "Hero"]
        );
    }
}
