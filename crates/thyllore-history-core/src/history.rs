use std::fmt;

use crate::budget::{HeldBytes, HistoryBudget};
use crate::entry::{BoxedEntry, DynEntry, SceneFamily};
use crate::gesture::GestureKey;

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

/// An entry on a stack with what it holds, measured when it was pushed and after each swap.
struct StackedEntry<Family: SceneFamily> {
    entry: BoxedEntry<Family>,
    held_bytes: HeldBytes,
}

impl<Family: SceneFamily> StackedEntry<Family> {
    fn measuring(entry: BoxedEntry<Family>) -> Self {
        let held_bytes = entry.held_bytes();

        Self { entry, held_bytes }
    }
}

impl<Family: SceneFamily> fmt::Debug for StackedEntry<Family> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.entry.fmt(formatter)
    }
}

/// A linear undo / redo history. Entries that leave it are returned, never dropped, so the caller releases what they own.
pub struct History<Family: SceneFamily> {
    undo_stack: Vec<StackedEntry<Family>>,
    redo_stack: Vec<StackedEntry<Family>>,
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
        let mut released: Vec<BoxedEntry<Family>> = self
            .redo_stack
            .drain(..)
            .map(|stacked| stacked.entry)
            .collect();

        if self.continues_last_gesture(&entry) {
            released.push(entry);
            return released;
        }

        self.undo_stack.push(StackedEntry::measuring(entry));
        released.extend(self.release_over_budget());
        released
    }

    pub fn budget(&self) -> HistoryBudget {
        self.budget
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
            .map(|stacked| stacked.entry)
            .collect()
    }

    pub fn undo(
        &mut self,
        scene: &mut Family::Scene<'_>,
    ) -> Result<Option<&'static str>, FailedSwap<Family>> {
        let Some(stacked) = self.undo_stack.pop() else {
            return Ok(None);
        };

        let swapped = swap_checked(stacked.entry, scene)?;
        let description = swapped.description();
        self.redo_stack.push(StackedEntry::measuring(swapped));
        Ok(Some(description))
    }

    pub fn redo(
        &mut self,
        scene: &mut Family::Scene<'_>,
    ) -> Result<Option<&'static str>, FailedSwap<Family>> {
        let Some(stacked) = self.redo_stack.pop() else {
            return Ok(None);
        };

        let swapped = swap_checked(stacked.entry, scene)?;
        let description = swapped.description();
        self.undo_stack.push(StackedEntry::measuring(swapped));
        Ok(Some(description))
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_description(&self) -> Option<&'static str> {
        self.next_undo().map(|entry| entry.description())
    }

    pub fn redo_description(&self) -> Option<&'static str> {
        self.next_redo().map(|entry| entry.description())
    }

    pub fn entries(&self) -> impl Iterator<Item = &DynEntry<Family>> + '_ {
        self.undo_stack
            .iter()
            .chain(&self.redo_stack)
            .map(|stacked| stacked.entry.as_ref())
    }

    pub fn next_undo(&self) -> Option<&DynEntry<Family>> {
        self.undo_stack.last().map(|stacked| stacked.entry.as_ref())
    }

    pub fn next_redo(&self) -> Option<&DynEntry<Family>> {
        self.redo_stack.last().map(|stacked| stacked.entry.as_ref())
    }

    /// Newest first.
    pub fn undo_descriptions(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.undo_stack
            .iter()
            .rev()
            .map(|stacked| stacked.entry.description())
    }

    /// Next to redo first.
    pub fn redo_descriptions(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.redo_stack
            .iter()
            .rev()
            .map(|stacked| stacked.entry.description())
    }

    pub fn held_bytes(&self) -> HeldBytes {
        held_by(&self.undo_stack) + held_by(&self.redo_stack)
    }

    fn continues_last_gesture(&self, entry: &BoxedEntry<Family>) -> bool {
        entry
            .gesture()
            .is_some_and(|gesture| self.is_last_gesture(gesture))
    }

    /// True while the entry next to undo is a step of `gesture`: a further step of it would stay out of
    /// the history, so whoever makes that step need not build its entry.
    pub fn is_last_gesture(&self, gesture: &GestureKey) -> bool {
        self.next_undo()
            .and_then(|last| last.gesture())
            .is_some_and(|last_gesture| last_gesture == gesture)
    }

    /// Entries over the entry limit leave from the oldest. Memory over the budget is given back by the
    /// redo entries farthest from the present, then by the oldest undo entries, and only while that
    /// lowers the excess. The entry next to the present stays on both sides, whatever it holds.
    fn release_over_budget(&mut self) -> Vec<BoxedEntry<Family>> {
        let mut released = Vec::new();

        while self.undo_stack.len() > self.budget.max_entries.max(1) {
            released.push(self.undo_stack.remove(0).entry);
        }
        while let Some(entry) = self.release_farthest_holder() {
            released.push(entry);
        }

        released
    }

    fn release_farthest_holder(&mut self) -> Option<BoxedEntry<Family>> {
        let excess = self.budget.excess_of(self.held_bytes());

        if held_by_all_but_nearest(&self.redo_stack).lowers(excess) {
            return Some(self.redo_stack.remove(0).entry);
        }
        if held_by_all_but_nearest(&self.undo_stack).lowers(excess) {
            return Some(self.undo_stack.remove(0).entry);
        }
        None
    }
}

/// A stack ends with the entry next to the present.
fn held_by_all_but_nearest<Family: SceneFamily>(stack: &[StackedEntry<Family>]) -> HeldBytes {
    let farther_entries = stack.split_last().map_or(&[][..], |(_, farther)| farther);

    held_by(farther_entries)
}

fn held_by<Family: SceneFamily>(entries: &[StackedEntry<Family>]) -> HeldBytes {
    entries
        .iter()
        .map(|stacked| stacked.held_bytes)
        .fold(HeldBytes::default(), |total, held| total + held)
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
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::rc::Rc;

    use anyhow::{ensure, Result};

    use super::*;
    use crate::entry::{HistoryEntry, SceneFamily};
    use crate::gesture::{EditTarget, GestureId, GestureKey};
    use crate::held_memory::HeldMemory;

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
    }

    impl HeldMemory for SlotEdit {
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

    fn gpu_budget(gpu_bytes: u64) -> HistoryBudget {
        HistoryBudget {
            max_entries: 100,
            cpu_bytes: None,
            gpu_bytes: Some(gpu_bytes),
        }
    }

    #[test]
    fn entries_that_hold_nothing_stay_when_only_the_newest_exceeds_the_budget() {
        let mut history = History::new(gpu_budget(100));
        let _ = push_holding(&mut history, 0, "small edit");
        let _ = push_holding(&mut history, 0, "another small edit");

        assert!(push_holding(&mut history, 500, "huge").is_empty());

        assert_eq!(history.undo_descriptions().count(), 3);
    }

    #[test]
    fn an_undone_entry_over_the_budget_stays_redoable_and_releases_no_undo_entry() {
        let mut history = History::new(gpu_budget(100));
        let mut slots = vec![0];
        let _ = push_holding(&mut history, 0, "small edit");
        let _ = push_holding(&mut history, 500, "huge");
        assert!(history.undo(&mut slots).is_ok());

        let released = history.set_budget(gpu_budget(100));

        assert!(released.is_empty());
        assert_eq!(history.redo_description(), Some("huge"));
        assert_eq!(history.undo_description(), Some("small edit"));
    }

    #[test]
    fn memory_over_the_budget_is_given_back_by_the_farthest_redo_entry_first() {
        let mut history = unbounded();
        let mut slots = vec![0];
        let _ = push_holding(&mut history, 60, "oldest");
        let _ = push_holding(&mut history, 60, "middle");
        let _ = push_holding(&mut history, 60, "undone first");
        let _ = push_holding(&mut history, 60, "undone last");
        assert!(history.undo(&mut slots).is_ok());
        assert!(history.undo(&mut slots).is_ok());

        let released = history.set_budget(gpu_budget(200));

        assert_eq!(released.len(), 1);
        assert_eq!(released[0].description(), "undone last");
        assert_eq!(history.redo_description(), Some("undone first"));
        assert_eq!(history.undo_descriptions().count(), 2);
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

    /// Holds memory only while its edit is undone, and counts how often it is measured.
    #[derive(Debug)]
    struct MeasuredEdit {
        is_undone: bool,
        measurements: Rc<Cell<u32>>,
    }

    impl HistoryEntry<SlotScene> for MeasuredEdit {
        fn description(&self) -> &'static str {
            "measured edit"
        }

        fn check(&self, _: &Slots) -> Result<()> {
            Ok(())
        }

        fn swap(&mut self, _: &mut Slots) -> Result<()> {
            self.is_undone = !self.is_undone;
            Ok(())
        }
    }

    impl HeldMemory for MeasuredEdit {
        fn held_bytes(&self) -> HeldBytes {
            self.measurements.set(self.measurements.get() + 1);

            HeldBytes {
                cpu: if self.is_undone { 64 } else { 0 },
                gpu: 0,
            }
        }
    }

    #[test]
    fn an_entry_is_measured_when_it_is_pushed_and_after_each_swap_only() {
        let mut history = unbounded();
        let mut slots = vec![1];
        let measurements = Rc::new(Cell::new(0));
        let _ = history.push(Box::new(MeasuredEdit {
            is_undone: false,
            measurements: Rc::clone(&measurements),
        }));

        let _ = history.set_budget(history.budget());
        let held_while_applied = history.held_bytes();
        let measurements_before_undo = measurements.get();
        assert!(history.undo(&mut slots).is_ok());
        let _ = history.set_budget(history.budget());

        assert_eq!(held_while_applied, HeldBytes::default());
        assert_eq!(measurements_before_undo, 1);
        assert_eq!(history.held_bytes(), HeldBytes { cpu: 64, gpu: 0 });
        assert_eq!(measurements.get(), 2);
    }
}
