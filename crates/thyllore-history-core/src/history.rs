use std::fmt;

use crate::budget::{HeldBytes, HistoryBudget};
use crate::entry::{BoxedEntry, DynEntry, SceneFamily};

/// An entry whose swap failed; it left the history and still owns what it held.
#[must_use]
pub struct FailedSwap<Family: SceneFamily> {
    pub entry: BoxedEntry<Family>,
    pub error: anyhow::Error,
}

impl<Family: SceneFamily> fmt::Debug for FailedSwap<Family> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FailedSwap")
            .field("entry", &self.entry)
            .field("error", &self.error)
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackSide {
    Undo,
    Redo,
}

/// A linear undo / redo history. Entries that leave it are returned, never dropped, so the caller releases what they own.
pub struct History<Family: SceneFamily> {
    undo_stack: Vec<BoxedEntry<Family>>,
    redo_stack: Vec<BoxedEntry<Family>>,
    budget: HistoryBudget,
}

impl<Family: SceneFamily> fmt::Debug for History<Family> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("History")
            .field("undo_stack", &self.undo_stack)
            .field("redo_stack", &self.redo_stack)
            .field("budget", &self.budget)
            .finish()
    }
}

impl<Family: SceneFamily> History<Family> {
    pub fn new(budget: HistoryBudget) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            budget,
        }
    }

    #[must_use]
    pub fn push(&mut self, entry: BoxedEntry<Family>) -> Vec<BoxedEntry<Family>> {
        let mut released: Vec<BoxedEntry<Family>> = self.redo_stack.drain(..).collect();

        if self.continues_last_gesture(&entry) {
            released.push(entry);
            return released;
        }

        self.undo_stack.push(entry);
        released.extend(self.release_over_budget());
        released
    }

    #[must_use]
    pub fn set_budget(&mut self, budget: HistoryBudget) -> Vec<BoxedEntry<Family>> {
        self.budget = budget;
        self.release_over_budget()
    }

    #[must_use]
    pub fn clear(&mut self) -> Vec<BoxedEntry<Family>> {
        self.undo_stack
            .drain(..)
            .chain(self.redo_stack.drain(..))
            .collect()
    }

    pub fn undo(
        &mut self,
        scene: &mut Family::Scene<'_>,
    ) -> Result<Option<&'static str>, FailedSwap<Family>> {
        let Some(entry) = self.undo_stack.pop() else {
            return Ok(None);
        };

        let swapped = swap_checked(entry, scene)?;
        let description = swapped.description();
        self.redo_stack.push(swapped);
        Ok(Some(description))
    }

    pub fn redo(
        &mut self,
        scene: &mut Family::Scene<'_>,
    ) -> Result<Option<&'static str>, FailedSwap<Family>> {
        let Some(entry) = self.redo_stack.pop() else {
            return Ok(None);
        };

        let swapped = swap_checked(entry, scene)?;
        let description = swapped.description();
        self.undo_stack.push(swapped);
        Ok(Some(description))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_description(&self) -> Option<&'static str> {
        self.undo_stack.last().map(|entry| entry.description())
    }

    pub fn redo_description(&self) -> Option<&'static str> {
        self.redo_stack.last().map(|entry| entry.description())
    }

    pub fn entries(&self) -> impl Iterator<Item = &DynEntry<Family>> + '_ {
        self.undo_stack
            .iter()
            .chain(&self.redo_stack)
            .map(|entry| entry.as_ref())
    }

    pub fn next_undo(&self) -> Option<&DynEntry<Family>> {
        self.undo_stack.last().map(|entry| entry.as_ref())
    }

    pub fn next_redo(&self) -> Option<&DynEntry<Family>> {
        self.redo_stack.last().map(|entry| entry.as_ref())
    }

    /// Newest first.
    pub fn undo_descriptions(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.undo_stack
            .iter()
            .rev()
            .map(|entry| entry.description())
    }

    /// Next to redo first.
    pub fn redo_descriptions(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.redo_stack
            .iter()
            .rev()
            .map(|entry| entry.description())
    }

    /// Visits each stack from the entry applied next and takes out the entries `leaves` names.
    #[must_use]
    pub fn release_matching(
        &mut self,
        mut leaves: impl FnMut(StackSide, &mut DynEntry<Family>) -> bool,
    ) -> Vec<BoxedEntry<Family>> {
        let mut released = Vec::new();

        for (side, stack) in [
            (StackSide::Undo, &mut self.undo_stack),
            (StackSide::Redo, &mut self.redo_stack),
        ] {
            let mut kept_from_top = Vec::with_capacity(stack.len());
            while let Some(mut entry) = stack.pop() {
                if leaves(side, entry.as_mut()) {
                    released.push(entry);
                } else {
                    kept_from_top.push(entry);
                }
            }

            kept_from_top.reverse();
            *stack = kept_from_top;
        }

        released
    }

    pub fn held_bytes(&self) -> HeldBytes {
        self.undo_stack
            .iter()
            .chain(&self.redo_stack)
            .map(|entry| entry.held_bytes())
            .fold(HeldBytes::default(), |total, held| total + held)
    }

    fn continues_last_gesture(&self, entry: &BoxedEntry<Family>) -> bool {
        let Some(gesture) = entry.gesture() else {
            return false;
        };

        self.undo_stack
            .last()
            .and_then(|last| last.gesture())
            .is_some_and(|last_gesture| last_gesture == gesture)
    }

    /// The newest undo entry stays even when it alone exceeds the budget.
    fn release_over_budget(&mut self) -> Vec<BoxedEntry<Family>> {
        let mut released = Vec::new();

        while !self.budget.allows(self.undo_stack.len(), self.held_bytes()) {
            if self.undo_stack.len() > 1 {
                released.push(self.undo_stack.remove(0));
            } else if !self.redo_stack.is_empty() {
                released.push(self.redo_stack.remove(0));
            } else {
                break;
            }
        }

        released
    }
}

fn swap_checked<Family: SceneFamily>(
    mut entry: BoxedEntry<Family>,
    scene: &mut Family::Scene<'_>,
) -> Result<BoxedEntry<Family>, FailedSwap<Family>> {
    let outcome = entry.check(scene).and_then(|()| entry.swap(scene));

    match outcome {
        Ok(()) => Ok(entry),
        Err(error) => Err(FailedSwap { entry, error }),
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;
    use std::collections::BTreeSet;

    use anyhow::{ensure, Result};

    use super::*;
    use crate::entry::{HistoryEntry, SceneFamily};
    use crate::gesture::{EditTarget, GestureId, GestureKey};

    type Slots = Vec<i32>;

    struct SlotScene;

    impl SceneFamily for SlotScene {
        type Scene<'a> = Slots;
        type Detached = ();
    }

    #[derive(Debug)]
    struct SlotEdit {
        slot: usize,
        other: i32,
        description: &'static str,
        gesture: Option<GestureKey>,
        held: HeldBytes,
    }

    impl HistoryEntry<SlotScene> for SlotEdit {
        fn description(&self) -> &'static str {
            self.description
        }

        fn check(&self, slots: &Slots) -> Result<()> {
            ensure!(self.slot < slots.len(), "slot {} is missing", self.slot);
            Ok(())
        }

        fn swap(&mut self, slots: &mut Slots) -> Result<()> {
            std::mem::swap(&mut slots[self.slot], &mut self.other);
            Ok(())
        }

        fn gesture(&self) -> Option<&GestureKey> {
            self.gesture.as_ref()
        }

        fn held_bytes(&self) -> HeldBytes {
            self.held
        }
    }

    fn edit_slot(
        history: &mut History<SlotScene>,
        slots: &mut Slots,
        slot: usize,
        value: i32,
        description: &'static str,
    ) -> Vec<BoxedEntry<SlotScene>> {
        let before = std::mem::replace(&mut slots[slot], value);
        history.push(Box::new(SlotEdit {
            slot,
            other: before,
            description,
            gesture: None,
            held: HeldBytes::default(),
        }))
    }

    fn drag_slot(
        history: &mut History<SlotScene>,
        slots: &mut Slots,
        gesture: u64,
        value: i32,
    ) -> Vec<BoxedEntry<SlotScene>> {
        let slot = 0;
        let before = std::mem::replace(&mut slots[slot], value);
        let target = EditTarget {
            owner: slot as u64,
            kind: TypeId::of::<i32>(),
        };
        history.push(Box::new(SlotEdit {
            slot,
            other: before,
            description: "drag",
            gesture: Some(GestureKey {
                gesture: GestureId(gesture),
                targets: BTreeSet::from([target]),
            }),
            held: HeldBytes::default(),
        }))
    }

    fn push_holding(
        history: &mut History<SlotScene>,
        gpu: u64,
        description: &'static str,
    ) -> Vec<&'static str> {
        let released = history.push(Box::new(SlotEdit {
            slot: 0,
            other: 0,
            description,
            gesture: None,
            held: HeldBytes { cpu: 0, gpu },
        }));
        released.iter().map(|entry| entry.description()).collect()
    }

    fn unbounded() -> History<SlotScene> {
        History::new(HistoryBudget::of_entries(100))
    }

    #[test]
    fn undo_restores_the_state_before_the_edit_and_redo_the_state_after() {
        let mut history = unbounded();
        let mut slots = vec![1, 2];
        let _ = edit_slot(&mut history, &mut slots, 0, 10, "first");
        let _ = edit_slot(&mut history, &mut slots, 1, 20, "second");

        assert_eq!(history.undo(&mut slots).ok(), Some(Some("second")));
        assert_eq!(slots, [10, 2]);
        assert_eq!(history.undo(&mut slots).ok(), Some(Some("first")));
        assert_eq!(slots, [1, 2]);
        assert_eq!(history.undo(&mut slots).ok(), Some(None));

        assert_eq!(history.redo(&mut slots).ok(), Some(Some("first")));
        assert_eq!(history.redo(&mut slots).ok(), Some(Some("second")));
        assert_eq!(slots, [10, 20]);
        assert_eq!(history.redo(&mut slots).ok(), Some(None));
    }

    #[test]
    fn a_new_edit_releases_the_undone_entries() {
        let mut history = unbounded();
        let mut slots = vec![1];
        let _ = edit_slot(&mut history, &mut slots, 0, 10, "undone");
        assert!(history.undo(&mut slots).is_ok());

        let released = edit_slot(&mut history, &mut slots, 0, 30, "new");

        assert_eq!(released.len(), 1);
        assert_eq!(released[0].description(), "undone");
        assert!(!history.can_redo());
    }

    #[test]
    fn steps_of_one_gesture_stay_one_entry_holding_the_value_before_the_drag() {
        let mut history = unbounded();
        let mut slots = vec![1];
        let _ = drag_slot(&mut history, &mut slots, 7, 2);
        let merged = drag_slot(&mut history, &mut slots, 7, 3);
        assert_eq!(merged.len(), 1);

        assert!(history.undo(&mut slots).is_ok());

        assert_eq!(slots, [1]);
        assert!(!history.can_undo());
    }

    #[test]
    fn a_second_gesture_on_the_same_target_is_a_second_entry() {
        let mut history = unbounded();
        let mut slots = vec![1];
        let _ = drag_slot(&mut history, &mut slots, 7, 2);
        let _ = drag_slot(&mut history, &mut slots, 8, 3);

        assert!(history.undo(&mut slots).is_ok());

        assert_eq!(slots, [2]);
        assert!(history.can_undo());
    }

    #[test]
    fn entries_beyond_the_entry_limit_leave_from_the_bottom() {
        let mut history = History::new(HistoryBudget::of_entries(2));
        let mut slots = vec![0];
        let _ = edit_slot(&mut history, &mut slots, 0, 1, "oldest");
        let _ = edit_slot(&mut history, &mut slots, 0, 2, "middle");

        let released = edit_slot(&mut history, &mut slots, 0, 3, "newest");

        assert_eq!(released.len(), 1);
        assert_eq!(released[0].description(), "oldest");
    }

    #[test]
    fn entries_beyond_the_memory_budget_leave_from_the_bottom() {
        let mut history = History::new(HistoryBudget {
            max_entries: 100,
            cpu_bytes: None,
            gpu_bytes: Some(100),
        });

        assert!(push_holding(&mut history, 60, "oldest").is_empty());
        assert_eq!(push_holding(&mut history, 60, "middle"), ["oldest"]);
        assert_eq!(history.held_bytes().gpu, 60);
    }

    #[test]
    fn the_newest_entry_stays_when_it_alone_exceeds_the_budget() {
        let mut history = History::new(HistoryBudget {
            max_entries: 100,
            cpu_bytes: None,
            gpu_bytes: Some(100),
        });
        let _ = push_holding(&mut history, 10, "small");

        assert_eq!(push_holding(&mut history, 500, "huge"), ["small"]);

        assert_eq!(history.undo_description(), Some("huge"));
    }

    #[test]
    fn a_smaller_budget_releases_what_no_longer_fits() {
        let mut history = unbounded();
        let _ = push_holding(&mut history, 60, "oldest");
        let _ = push_holding(&mut history, 60, "newest");

        let released = history.set_budget(HistoryBudget {
            max_entries: 100,
            cpu_bytes: None,
            gpu_bytes: Some(100),
        });

        assert_eq!(released.len(), 1);
        assert_eq!(released[0].description(), "oldest");
    }

    #[test]
    fn a_swap_that_misses_its_target_writes_nothing_and_hands_the_entry_back() {
        let mut history = unbounded();
        let mut slots = vec![1, 2];
        let _ = edit_slot(
            &mut history,
            &mut slots,
            1,
            20,
            "edit of a slot that leaves",
        );
        slots.truncate(1);

        let failed = history.undo(&mut slots).expect_err("the slot is missing");

        assert_eq!(failed.entry.description(), "edit of a slot that leaves");
        assert_eq!(slots, [1]);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn clear_hands_back_every_entry_of_both_stacks() {
        let mut history = unbounded();
        let mut slots = vec![1];
        let _ = edit_slot(&mut history, &mut slots, 0, 2, "undone");
        let _ = edit_slot(&mut history, &mut slots, 0, 3, "kept");
        assert!(history.undo(&mut slots).is_ok());

        assert_eq!(history.clear().len(), 2);
        assert!(!history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn release_matching_takes_the_named_entries_out_of_both_stacks_and_returns_them() {
        let mut history = unbounded();
        let mut slots = vec![1, 2];
        let _ = edit_slot(&mut history, &mut slots, 0, 10, "kept undo");
        let _ = edit_slot(&mut history, &mut slots, 0, 11, "leaving undo");
        let _ = edit_slot(&mut history, &mut slots, 1, 20, "leaving redo");
        let _ = edit_slot(&mut history, &mut slots, 1, 21, "kept redo");
        assert!(history.undo(&mut slots).is_ok());
        assert!(history.undo(&mut slots).is_ok());

        let mut visited = Vec::new();
        let released = history.release_matching(|side, entry| {
            visited.push((side, entry.description()));
            entry.description().starts_with("leaving")
        });

        assert_eq!(
            visited,
            [
                (StackSide::Undo, "leaving undo"),
                (StackSide::Undo, "kept undo"),
                (StackSide::Redo, "leaving redo"),
                (StackSide::Redo, "kept redo"),
            ]
        );
        let released_descriptions: Vec<&str> =
            released.iter().map(|entry| entry.description()).collect();
        assert_eq!(released_descriptions, ["leaving undo", "leaving redo"]);
        assert_eq!(
            history.undo_descriptions().collect::<Vec<_>>(),
            ["kept undo"]
        );
        assert_eq!(
            history.redo_descriptions().collect::<Vec<_>>(),
            ["kept redo"]
        );
    }
}
