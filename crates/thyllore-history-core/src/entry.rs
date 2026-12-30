use std::any::Any;
use std::fmt::Debug;

use anyhow::Result;

use crate::budget::HeldBytes;
use crate::gesture::GestureKey;

/// Names the state a history edits; `Scene` is that state as borrowed while one entry is applied.
pub trait SceneFamily: 'static {
    type Scene<'a>;

    /// What an entry keeps out of the scene and cannot release by being dropped.
    type Detached;
}

/// One step of a linear history: it holds the state on the other side of an edit and trades it with the live state.
pub trait HistoryEntry<Family: SceneFamily>: Debug + Any {
    fn description(&self) -> &'static str;

    /// Fails when `swap` would miss one of its targets, before anything is written.
    fn check(&self, scene: &Family::Scene<'_>) -> Result<()>;

    fn swap(&mut self, scene: &mut Family::Scene<'_>) -> Result<()>;

    fn gesture(&self) -> Option<&GestureKey> {
        None
    }

    fn held_bytes(&self) -> HeldBytes {
        HeldBytes::default()
    }

    /// Hands over what the entry keeps out of the scene, once the entry left the history.
    fn take_detached(&mut self) -> Vec<Family::Detached> {
        Vec::new()
    }
}

/// What the history calls the edit a command makes; derived with `EditLabel` from the name of the
/// command or of its variant, unless `#[edit_label("..")]` says otherwise.
pub trait EditLabel {
    fn edit_label(&self) -> &'static str;
}

pub type DynEntry<Family> = dyn HistoryEntry<Family>;

pub type BoxedEntry<Family> = Box<DynEntry<Family>>;
