use std::fmt::Debug;

use anyhow::Result;

use crate::budget::HeldBytes;
use crate::gesture::GestureKey;

/// One step of a linear history: it holds the state on the other side of an edit and trades it with the live state.
pub trait HistoryEntry<Scene>: Debug {
    fn description(&self) -> &'static str;

    /// Fails when `swap` would miss one of its targets, before anything is written.
    fn check(&self, scene: &Scene) -> Result<()>;

    fn swap(&mut self, scene: &mut Scene) -> Result<()>;

    fn gesture(&self) -> Option<&GestureKey> {
        None
    }

    fn held_bytes(&self) -> HeldBytes {
        HeldBytes::default()
    }
}

pub type BoxedEntry<Scene> = Box<dyn HistoryEntry<Scene>>;
