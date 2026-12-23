use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::Deserialize;

use super::id::TurnId;
use super::turn::TurnRecord;

const LOCK_SUFFIX: &str = ".lock";
const STAGING_SUFFIX: &str = ".tmp";

/// One queued line with the fields the editor lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueuedTurn {
    pub turn_id: TurnId,
    pub utterance: Option<String>,
    pub line: String,
}

#[derive(Deserialize)]
struct QueuedLineHead {
    turn_id: TurnId,
    utterance: Option<String>,
}

/// Appends one line; beyond `turn_limit` the oldest lines leave.
pub fn append_queued_turn(
    queue_path: &Path,
    record: &TurnRecord,
    turn_limit: usize,
) -> anyhow::Result<()> {
    let line = serde_json::to_string(record).context("failed to serialize a helm turn")?;
    create_parent_directory(queue_path)?;
    let _lock = lock_queue_file(queue_path)?;

    let mut queued = read_parsable_lines(queue_path)?;
    queued.push(line);
    if queued.len() > turn_limit {
        let oldest_kept = queued.len() - turn_limit;
        return replace_queue_file(queue_path, &queued[oldest_kept..]);
    }

    append_last_line(queue_path, &queued)
}

pub fn read_queued_turns(queue_path: &Path) -> anyhow::Result<Vec<QueuedTurn>> {
    if !queue_path.exists() {
        return Ok(Vec::new());
    }
    let _lock = lock_queue_file(queue_path)?;

    let queued = read_parsable_lines(queue_path)?
        .into_iter()
        .filter_map(parse_queued_turn)
        .collect();
    Ok(queued)
}

/// Removes the named turns and leaves every other line as it is.
pub fn remove_queued_turns(queue_path: &Path, removed: &[TurnId]) -> anyhow::Result<()> {
    if !queue_path.exists() {
        return Ok(());
    }
    let _lock = lock_queue_file(queue_path)?;

    let kept: Vec<String> = read_parsable_lines(queue_path)?
        .into_iter()
        .filter_map(parse_queued_turn)
        .filter(|queued| !removed.contains(&queued.turn_id))
        .map(|queued| queued.line)
        .collect();
    replace_queue_file(queue_path, &kept)
}

pub fn clear_queue(queue_path: &Path) -> anyhow::Result<()> {
    if !queue_path.exists() {
        return Ok(());
    }
    let _lock = lock_queue_file(queue_path)?;

    match fs::remove_file(queue_path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("failed to remove {}", queue_path.display()))
        }
        Ok(()) | Err(_) => Ok(()),
    }
}

/// The file beside the queue that an engine locks; `suffix` names what the lock is for.
pub(super) fn open_lock_file(queue_path: &Path, suffix: &str) -> anyhow::Result<File> {
    let lock_path = sibling_path_of(queue_path, suffix);
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("failed to open {}", lock_path.display()))
}

/// The lock every engine working from the same queue file takes; it ends when the file is dropped.
fn lock_queue_file(queue_path: &Path) -> anyhow::Result<File> {
    let lock_file = open_lock_file(queue_path, LOCK_SUFFIX)?;
    lock_file
        .lock()
        .with_context(|| format!("failed to lock {}", queue_path.display()))?;
    Ok(lock_file)
}

fn parse_queued_turn(line: String) -> Option<QueuedTurn> {
    let head: QueuedLineHead = serde_json::from_str(&line).ok()?;
    Some(QueuedTurn {
        turn_id: head.turn_id,
        utterance: head.utterance,
        line,
    })
}

/// A line cut short by a crash, inside a character included, does not parse and is left out.
fn read_parsable_lines(queue_path: &Path) -> anyhow::Result<Vec<String>> {
    if !queue_path.exists() {
        return Ok(Vec::new());
    }

    let bytes =
        fs::read(queue_path).with_context(|| format!("failed to read {}", queue_path.display()))?;
    let lines = bytes
        .split(|&byte| byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .filter(|line| serde_json::from_str::<QueuedLineHead>(line).is_ok())
        .map(str::to_string)
        .collect();
    Ok(lines)
}

fn append_last_line(queue_path: &Path, queued: &[String]) -> anyhow::Result<()> {
    let Some(last_line) = queued.last() else {
        return Ok(());
    };
    if ends_with_partial_line(queue_path)? {
        return replace_queue_file(queue_path, queued);
    }

    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(queue_path)
        .with_context(|| format!("failed to open {}", queue_path.display()))?;
    file.write_all(format!("{last_line}\n").as_bytes())
        .with_context(|| format!("failed to append to {}", queue_path.display()))
}

fn ends_with_partial_line(queue_path: &Path) -> anyhow::Result<bool> {
    if !queue_path.exists() {
        return Ok(false);
    }

    let bytes =
        fs::read(queue_path).with_context(|| format!("failed to read {}", queue_path.display()))?;
    Ok(bytes.last().is_some_and(|&last| last != b'\n'))
}

fn replace_queue_file(queue_path: &Path, lines: &[String]) -> anyhow::Result<()> {
    let mut content = lines.join("\n");
    if !content.is_empty() {
        content.push('\n');
    }

    let staging_path = sibling_path_of(queue_path, STAGING_SUFFIX);
    fs::write(&staging_path, content)
        .with_context(|| format!("failed to write {}", staging_path.display()))?;
    fs::rename(&staging_path, queue_path)
        .with_context(|| format!("failed to replace {}", queue_path.display()))
}

fn sibling_path_of(queue_path: &Path, suffix: &str) -> PathBuf {
    let mut sibling_name = queue_path.as_os_str().to_os_string();
    sibling_name.push(suffix);
    PathBuf::from(sibling_name)
}

fn create_parent_directory(queue_path: &Path) -> anyhow::Result<()> {
    let Some(parent) = queue_path.parent() else {
        return Ok(());
    };
    fs::create_dir_all(parent).with_context(|| format!("failed to create {}", parent.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::helm::day::EpochDay;
    use crate::feedback::helm::id::SessionId;
    use crate::feedback::helm::redact::redact_utterance;
    use crate::feedback::helm::turn::{
        InputOrigin, InputTurn, Judgement, RecordedMode, SessionContext, TurnEvent, TurnPosition,
        TurnSettings,
    };

    const TURN_LIMIT: usize = 5000;

    fn record_of(utterance: &str) -> TurnRecord {
        TurnRecord::new(
            SessionContext {
                session_id: SessionId::generate(),
                origin: InputOrigin::Interactive,
                bundle: "bundle".to_string(),
                exemplars_sha256: None,
                engine_version: "0.0.1".to_string(),
            },
            TurnPosition {
                seq: 0,
                gap_ms: None,
                day: EpochDay::from_unix_seconds(0),
            },
            TurnSettings {
                mode: RecordedMode::ReadOnly,
                confirm_all: true,
                tau_reject: 0.5,
                tau_confirm: 0.75,
            },
            TurnEvent::Input(InputTurn {
                utterance: redact_utterance(utterance, &[], 512),
                judgement: Judgement::Unavailable,
            }),
        )
    }

    fn queued_utterances(queue_path: &Path) -> Vec<String> {
        read_queued_turns(queue_path)
            .expect("read")
            .into_iter()
            .filter_map(|queued| queued.utterance)
            .collect()
    }

    #[test]
    fn a_missing_queue_reads_as_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");

        assert!(read_queued_turns(&queue_path).expect("read").is_empty());
        assert!(!queue_path.exists());
    }

    #[test]
    fn turns_are_read_back_in_the_order_they_were_appended() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("nested").join("queue.jsonl");

        for utterance in ["first", "second", "third"] {
            append_queued_turn(&queue_path, &record_of(utterance), TURN_LIMIT).expect("append");
        }

        assert_eq!(queued_utterances(&queue_path), ["first", "second", "third"]);
    }

    #[test]
    fn the_oldest_turns_leave_when_the_limit_is_passed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");

        for utterance in ["first", "second", "third"] {
            append_queued_turn(&queue_path, &record_of(utterance), 2).expect("append");
        }

        assert_eq!(queued_utterances(&queue_path), ["second", "third"]);
    }

    #[test]
    fn only_the_named_turns_are_removed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let sent = record_of("sent");
        append_queued_turn(&queue_path, &sent, TURN_LIMIT).expect("append");
        append_queued_turn(&queue_path, &record_of("unsent"), TURN_LIMIT).expect("append");

        remove_queued_turns(&queue_path, &[sent.turn_id().clone()]).expect("remove");

        assert_eq!(queued_utterances(&queue_path), ["unsent"]);
    }

    #[test]
    fn a_line_cut_short_does_not_damage_the_lines_around_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        append_queued_turn(&queue_path, &record_of("before"), TURN_LIMIT).expect("append");
        let mut file = OpenOptions::new()
            .append(true)
            .open(&queue_path)
            .expect("open");
        file.write_all(br#"{"schema":"helm_feedback/v1","turn_id":"cut"#)
            .expect("write");
        drop(file);

        append_queued_turn(&queue_path, &record_of("after"), TURN_LIMIT).expect("append");

        assert_eq!(queued_utterances(&queue_path), ["before", "after"]);
    }

    #[test]
    fn a_line_cut_inside_a_character_leaves_the_queue_usable() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        append_queued_turn(&queue_path, &record_of("before"), TURN_LIMIT).expect("append");
        let cut_line = r#"{"turn_id":"cut","utterance":"再"#.as_bytes();
        let mut file = OpenOptions::new()
            .append(true)
            .open(&queue_path)
            .expect("open");
        file.write_all(&cut_line[..cut_line.len() - 1])
            .expect("write");
        drop(file);

        assert_eq!(queued_utterances(&queue_path), ["before"]);
        append_queued_turn(&queue_path, &record_of("after"), TURN_LIMIT).expect("append");

        assert_eq!(queued_utterances(&queue_path), ["before", "after"]);
    }

    #[test]
    fn a_queue_locked_by_another_engine_is_read_once_the_lock_ends() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        append_queued_turn(&queue_path, &record_of("queued"), TURN_LIMIT).expect("append");
        let other_engine_lock = lock_queue_file(&queue_path).expect("lock");
        let (read_sender, read_receiver) = std::sync::mpsc::channel();

        let reader_path = queue_path.clone();
        let reader = std::thread::spawn(move || {
            let _ = read_sender.send(queued_utterances(&reader_path));
        });

        assert!(read_receiver
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_err());
        drop(other_engine_lock);
        assert_eq!(read_receiver.recv().expect("read"), ["queued"]);
        reader.join().expect("reader");
    }

    #[test]
    fn clearing_removes_the_file_and_tolerates_its_absence() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        append_queued_turn(&queue_path, &record_of("turn"), TURN_LIMIT).expect("append");

        clear_queue(&queue_path).expect("clear");
        clear_queue(&queue_path).expect("clear again");

        assert!(!queue_path.exists());
    }
}
