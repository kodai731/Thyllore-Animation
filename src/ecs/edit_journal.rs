use std::any::TypeId;
use std::collections::{BTreeSet, HashSet};

use thyllore_history_core::{BoxedEntry, EditTarget, HistoryPolicy};

use crate::ecs::resource::{ComponentEdit, ResourceEdit};
use crate::ecs::storage::Component;
use crate::ecs::world::{Entity, Resource, World};
use crate::ecs::SceneEditFamily;

pub type SceneEntry = BoxedEntry<SceneEditFamily>;

/// A value as the open edit scope found it, before the first write of the scope.
trait CapturedState {
    fn target(&self) -> EditTarget;

    fn type_name(&self) -> &'static str;

    /// `None` when the scope left the value as it found it, or its owner left the scene.
    fn into_entry(self: Box<Self>, world: &World, description: &'static str) -> Option<SceneEntry>;
}

struct CapturedComponent<C> {
    entity: Entity,
    before: Option<C>,
}

impl<C: Component> CapturedState for CapturedComponent<C> {
    fn type_name(&self) -> &'static str {
        std::any::type_name::<C>()
    }

    fn target(&self) -> EditTarget {
        EditTarget {
            owner: self.entity,
            kind: TypeId::of::<C>(),
        }
    }

    fn into_entry(self: Box<Self>, world: &World, description: &'static str) -> Option<SceneEntry> {
        if !world.is_alive(self.entity) {
            return None;
        }

        let is_unchanged = match (world.get_component::<C>(self.entity), &self.before) {
            (Some(now), Some(before)) => now.is_unchanged_since(before),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if is_unchanged {
            return None;
        }

        Some(Box::new(ComponentEdit::holding(
            self.entity,
            self.before,
            description,
        )))
    }
}

struct CapturedResource<R> {
    before: Option<R>,
}

impl<R: Resource + HistoryPolicy> CapturedState for CapturedResource<R> {
    fn type_name(&self) -> &'static str {
        std::any::type_name::<R>()
    }

    fn target(&self) -> EditTarget {
        EditTarget {
            owner: 0,
            kind: TypeId::of::<R>(),
        }
    }

    fn into_entry(self: Box<Self>, world: &World, description: &'static str) -> Option<SceneEntry> {
        let is_unchanged = match (world.get_resource::<R>(), &self.before) {
            (Some(now), Some(before)) => now.is_unchanged_since(before),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if is_unchanged {
            return None;
        }

        Some(Box::new(ResourceEdit::holding(self.before, description)))
    }
}

enum JournalRecord {
    Captured(Box<dyn CapturedState>),
    Noted(SceneEntry),
}

/// What an entry noted in the scope holds of an entity that stays: its descendants and its components of
/// `kinds`. The journal keeps no second copy of them.
struct HeldContents {
    owner: Entity,
    kinds: Vec<TypeId>,
}

/// What one edit scope wrote, in the order of the writes: the values of recorded types before their first
/// write, the entities it spawned and the entries an edit made by itself.
#[derive(Default)]
pub struct EditJournal {
    records: Vec<JournalRecord>,
    seen_components: HashSet<(Entity, TypeId)>,
    seen_resources: HashSet<TypeId>,
    spawned: Vec<Entity>,
    held_contents: Vec<HeldContents>,
    pause_depth: u32,
}

impl EditJournal {
    pub(crate) fn is_capturing(&self) -> bool {
        self.pause_depth == 0
    }

    pub(crate) fn pause(&mut self) {
        self.pause_depth += 1;
    }

    pub(crate) fn resume(&mut self) {
        self.pause_depth = self.pause_depth.saturating_sub(1);
    }

    pub(crate) fn note_spawned(&mut self, entity: Entity) {
        self.spawned.push(entity);
    }

    /// An entity an earlier scope spawned without recording it joins the scene in this scope.
    pub(crate) fn adopt_spawned(&mut self, entity: Entity) {
        if let Err(position) = self.spawned.binary_search(&entity) {
            self.spawned.insert(position, entity);
        }
    }

    pub(crate) fn hold_contents(&mut self, owner: Entity, kinds: Vec<TypeId>) {
        self.held_contents.push(HeldContents { owner, kinds });
    }

    fn is_held_by_entry(&self, entity: Entity, kind: TypeId) -> bool {
        self.held_contents
            .iter()
            .any(|held| held.owner == entity && held.kinds.contains(&kind))
    }

    pub(crate) fn note_entry(&mut self, entry: SceneEntry) {
        self.records.push(JournalRecord::Noted(entry));
    }

    /// Ids grow with every spawn, so the spawned list is sorted.
    fn is_spawned_here(&self, entity: Entity) -> bool {
        self.spawned.binary_search(&entity).is_ok()
    }

    pub(crate) fn capture_component<C: Component>(
        &mut self,
        entity: Entity,
        read_before: impl FnOnce() -> Option<C>,
    ) {
        if self.is_spawned_here(entity) || self.is_held_by_entry(entity, TypeId::of::<C>()) {
            return;
        }
        if !self.seen_components.insert((entity, TypeId::of::<C>())) {
            return;
        }

        self.records
            .push(JournalRecord::Captured(Box::new(CapturedComponent {
                entity,
                before: read_before(),
            })));
    }

    pub(crate) fn capture_resource<R: Resource + HistoryPolicy>(&mut self, resource: &R) {
        if !self.seen_resources.insert(TypeId::of::<R>()) {
            return;
        }
        let Some(before) = resource.snapshot_for_history() else {
            return;
        };

        self.records
            .push(JournalRecord::Captured(Box::new(CapturedResource {
                before: Some(before),
            })));
    }

    /// The world held no `R` before the first write of the scope.
    pub(crate) fn capture_absent_resource<R: Resource + HistoryPolicy>(&mut self) {
        if !self.seen_resources.insert(TypeId::of::<R>()) {
            return;
        }

        self.records
            .push(JournalRecord::Captured(Box::new(CapturedResource::<R> {
                before: None,
            })));
    }

    /// The entries of the scope in the order of its writes, the values they hold and the entities the scope
    /// spawned that are still in the scene.
    pub fn close(self, world: &World, description: &'static str) -> ClosedJournal {
        let mut closed = ClosedJournal {
            spawned: self
                .spawned
                .into_iter()
                .filter(|entity| world.is_alive(*entity))
                .collect(),
            contents_owners: self.held_contents.iter().map(|held| held.owner).collect(),
            ..ClosedJournal::default()
        };

        for record in self.records {
            match record {
                JournalRecord::Noted(entry) => {
                    closed.entries.push(entry);
                    closed.has_noted_entries = true;
                }
                JournalRecord::Captured(captured) => {
                    let target = captured.target();
                    if let Some(entry) = captured.into_entry(world, description) {
                        closed.entries.push(entry);
                        closed.targets.insert(target);
                    }
                }
            }
        }
        closed
    }

    /// What a scope that is no edit wrote: the recorded types it changed, and the entries noted in it.
    pub(crate) fn close_unrecorded(self, world: &World) -> UnrecordedWrites {
        let mut writes = UnrecordedWrites::default();

        for record in self.records {
            match record {
                JournalRecord::Noted(entry) => writes.noted_entries.push(entry),
                JournalRecord::Captured(captured) => {
                    let type_name = captured.type_name();
                    if captured.into_entry(world, "").is_some() {
                        writes.changed_types.push(type_name);
                    }
                }
            }
        }
        writes
    }
}

#[derive(Default)]
pub(crate) struct UnrecordedWrites {
    pub(crate) changed_types: Vec<&'static str>,
    pub(crate) noted_entries: Vec<SceneEntry>,
}

#[derive(Default)]
pub struct ClosedJournal {
    pub entries: Vec<SceneEntry>,
    pub targets: BTreeSet<EditTarget>,
    pub spawned: Vec<Entity>,
    /// The entities whose descendants an entry of the scope holds.
    pub contents_owners: Vec<Entity>,
    pub has_noted_entries: bool,
}
