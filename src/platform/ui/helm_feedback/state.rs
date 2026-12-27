#![cfg(feature = "ml")]

use std::path::Path;
use std::rc::Rc;
use std::time::SystemTime;

use thyllore_ml_core::feedback::helm::{read_queued_turns, QueuedTurn};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct QueueFileStamp {
    modified: Option<SystemTime>,
    byte_length: u64,
}

/// The queue file as it was last read, read again only once the file changed.
#[derive(Clone, Debug, Default)]
pub(super) struct QueueSnapshot {
    stamp: Option<QueueFileStamp>,
    turns: Rc<Vec<QueuedTurn>>,
}

#[derive(Clone, Debug, Default, thyllore_history_core::Unrecorded)]
#[unrecorded(view)]
pub(crate) struct FeedbackWindowState {
    pub is_open: bool,
    pub shows_sample: bool,
    pub(super) queue: QueueSnapshot,
}

fn read_queue_file_stamp(queue_path: &Path) -> Option<QueueFileStamp> {
    let metadata = std::fs::metadata(queue_path).ok()?;
    Some(QueueFileStamp {
        modified: metadata.modified().ok(),
        byte_length: metadata.len(),
    })
}

pub(super) fn read_current_queue(
    snapshot: &mut QueueSnapshot,
    queue_path: &Path,
) -> Rc<Vec<QueuedTurn>> {
    let stamp = read_queue_file_stamp(queue_path);
    if stamp == snapshot.stamp {
        return Rc::clone(&snapshot.turns);
    }

    let turns = read_queued_turns(queue_path).unwrap_or_else(|e| {
        log_warn!("helm feedback: queue not read: {:#}", e);
        Vec::new()
    });
    snapshot.stamp = stamp;
    snapshot.turns = Rc::new(turns);
    Rc::clone(&snapshot.turns)
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUEUED_LINE: &str = r#"{"turn_id":"a","utterance":"play"}"#;

    #[test]
    fn a_missing_queue_is_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut snapshot = QueueSnapshot::default();

        let turns = read_current_queue(&mut snapshot, &dir.path().join("queue.jsonl"));

        assert!(turns.is_empty());
    }

    #[test]
    fn the_queue_is_read_again_only_after_the_file_changed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let mut snapshot = QueueSnapshot::default();
        std::fs::write(&queue_path, format!("{QUEUED_LINE}\n")).expect("write");

        let first = read_current_queue(&mut snapshot, &queue_path);
        let unchanged = read_current_queue(&mut snapshot, &queue_path);
        std::fs::write(&queue_path, format!("{QUEUED_LINE}\n{QUEUED_LINE}\n")).expect("write");
        let grown = read_current_queue(&mut snapshot, &queue_path);
        std::fs::remove_file(&queue_path).expect("remove");
        let removed = read_current_queue(&mut snapshot, &queue_path);

        assert_eq!(first.len(), 1);
        assert!(Rc::ptr_eq(&first, &unchanged));
        assert_eq!(grown.len(), 2);
        assert!(removed.is_empty());
    }
}
