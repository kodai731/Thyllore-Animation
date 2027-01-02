use crate::budget::HeldBytes;
use crate::held_memory::HeldMemory;

/// Why undo does not cover a type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnrecordedReason {
    /// Viewpoint, selection, panels, playback position.
    View,
    /// Rebuilt from other state.
    Derived,
    /// Queues, requests, worker state.
    Transient,
    /// A container whose contents are recorded one by one.
    Asset,
    /// Which entities exist and how they hang together; an entry that detaches entities carries it.
    Structure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recording {
    Recorded,
    Unrecorded(UnrecordedReason),
}

/// States whether undo covers a type; derived with `Recorded` or `Unrecorded`, never written by hand.
pub trait HistoryPolicy: Sized + 'static {
    const RECORDING: Recording;

    /// The value an edit is about to write, kept as the other side of that edit.
    fn snapshot_for_history(&self) -> Option<Self>;

    fn is_unchanged_since(&self, before: &Self) -> bool;

    /// What a value `snapshot_for_history` returned holds; an unrecorded type has no snapshot.
    fn snapshot_held_bytes(snapshot: &Self) -> HeldBytes;
}

/// A type whose edits become history entries.
pub trait Recorded: HistoryPolicy + HeldMemory + Clone + PartialEq {}

/// A type a scene file may hold: an edit undo covers, or a view undo leaves alone.
pub trait Persisted: HistoryPolicy {}
