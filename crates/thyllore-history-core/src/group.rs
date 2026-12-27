use anyhow::Result;

use crate::budget::HeldBytes;
use crate::entry::{BoxedEntry, HistoryEntry, SceneFamily};
use crate::gesture::GestureKey;

/// The entries of one edit, in the order the edit made them: they are taken back last first.
pub struct HistoryGroup<Family: SceneFamily> {
    entries: Vec<BoxedEntry<Family>>,
    description: &'static str,
    gesture: Option<GestureKey>,
}

impl<Family: SceneFamily> std::fmt::Debug for HistoryGroup<Family> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HistoryGroup")
            .field("entries", &self.entries)
            .field("description", &self.description)
            .finish()
    }
}

impl<Family: SceneFamily> HistoryGroup<Family> {
    pub fn new(description: &'static str) -> Self {
        Self {
            entries: Vec::new(),
            description,
            gesture: None,
        }
    }

    pub fn of_entries(description: &'static str, entries: Vec<BoxedEntry<Family>>) -> Self {
        Self {
            entries,
            description,
            gesture: None,
        }
    }

    /// The group is a step of `gesture`: a following group with an equal key stays out of the history.
    pub fn with_gesture(mut self, gesture: GestureKey) -> Self {
        self.gesture = Some(gesture);
        self
    }

    pub fn push(&mut self, entry: impl HistoryEntry<Family>) {
        self.entries.push(Box::new(entry));
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl<Family: SceneFamily> HistoryEntry<Family> for HistoryGroup<Family> {
    fn description(&self) -> &'static str {
        self.description
    }

    fn check(&self, scene: &Family::Scene<'_>) -> Result<()> {
        self.entries.iter().try_for_each(|entry| entry.check(scene))
    }

    fn swap(&mut self, scene: &mut Family::Scene<'_>) -> Result<()> {
        for entry in self.entries.iter_mut().rev() {
            entry.swap(scene)?;
        }
        self.entries.reverse();
        Ok(())
    }

    fn gesture(&self) -> Option<&GestureKey> {
        self.gesture.as_ref()
    }

    fn held_bytes(&self) -> HeldBytes {
        self.entries
            .iter()
            .map(|entry| entry.held_bytes())
            .fold(HeldBytes::default(), |total, held| total + held)
    }

    fn take_detached(&mut self) -> Vec<Family::Detached> {
        self.entries
            .iter_mut()
            .flat_map(|entry| entry.take_detached())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::ensure;

    struct Log;

    impl SceneFamily for Log {
        type Scene<'a> = Vec<&'static str>;
        type Detached = &'static str;
    }

    #[derive(Debug)]
    struct Step {
        name: &'static str,
        is_applicable: bool,
    }

    impl HistoryEntry<Log> for Step {
        fn description(&self) -> &'static str {
            self.name
        }

        fn check(&self, _: &Vec<&'static str>) -> Result<()> {
            ensure!(self.is_applicable, "{} has no target", self.name);
            Ok(())
        }

        fn swap(&mut self, log: &mut Vec<&'static str>) -> Result<()> {
            log.push(self.name);
            Ok(())
        }

        fn take_detached(&mut self) -> Vec<&'static str> {
            vec![self.name]
        }
    }

    fn group_of(steps: &[(&'static str, bool)]) -> HistoryGroup<Log> {
        let mut group = HistoryGroup::new("group");
        for &(name, is_applicable) in steps {
            group.push(Step {
                name,
                is_applicable,
            });
        }
        group
    }

    #[test]
    fn a_group_is_taken_back_last_entry_first_and_applied_again_in_the_order_of_the_edit() {
        let mut group = group_of(&[("first", true), ("second", true)]);
        let mut log = Vec::new();

        group.swap(&mut log).expect("undo");
        group.swap(&mut log).expect("redo");

        assert_eq!(log, ["second", "first", "first", "second"]);
    }

    #[test]
    fn a_group_with_one_entry_that_misses_its_target_fails_the_check() {
        let group = group_of(&[("first", true), ("second", false)]);

        assert!(group.check(&Vec::new()).is_err());
    }

    #[test]
    fn a_group_hands_over_what_every_entry_keeps_out_of_the_scene() {
        let mut group = group_of(&[("first", true), ("second", true)]);

        assert_eq!(group.take_detached(), ["first", "second"]);
    }
}
