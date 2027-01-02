use std::any::TypeId;
use std::collections::BTreeSet;

/// One continuous user interaction, such as a slider or gizmo drag from press to release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, thyllore_history_derive::HeldMemory)]
pub struct GestureId(pub u64);

/// A value an edit wrote: `owner` is the id of what holds it, `kind` the type of the value.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, thyllore_history_derive::HeldMemory,
)]
pub struct EditTarget {
    pub owner: u64,
    pub kind: TypeId,
}

/// Entries with equal keys are steps of one gesture and stay one entry.
#[derive(Clone, Debug, PartialEq, Eq, thyllore_history_derive::HeldMemory)]
pub struct GestureKey {
    pub gesture: GestureId,
    pub targets: BTreeSet<EditTarget>,
}
