use std::path::Path;

use anyhow::Context;
use serde_json::Value;

use super::id::SubmitterId;
use super::queue::{read_queued_turns, remove_queued_turns, QueuedTurn};
use crate::feedback::transport::{post_gzip_jsonl, GzipJsonlPost};

const TURNS_PATH: &str = "/v1/turns";
const SUBMITTER_FIELD: &str = "submitter_id";

/// Where the helm turns are sent and the key that lets them in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnEndpoint {
    url: String,
    ingest_token: String,
}

impl TurnEndpoint {
    /// Takes the worker's address with or without the turns path.
    pub fn new(worker_url: &str, ingest_token: impl Into<String>) -> Self {
        let trimmed = worker_url.trim().trim_end_matches('/');
        let url = if trimmed.ends_with(TURNS_PATH) {
            trimmed.to_string()
        } else {
            format!("{trimmed}{TURNS_PATH}")
        };

        Self {
            url,
            ingest_token: ingest_token.into(),
        }
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

/// One send of the oldest queued turns.
pub struct TurnBatch<'a> {
    pub endpoint: &'a TurnEndpoint,
    pub submitter: &'a SubmitterId,
    pub user_agent: &'a str,
    pub turn_limit: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    NothingQueued,
    Sent { turn_count: usize },
}

pub fn count_queued_turns(queue_path: &Path) -> anyhow::Result<usize> {
    Ok(read_queued_turns(queue_path)?.len())
}

/// Sends the oldest turns and removes them from the queue only once the endpoint accepted them.
pub fn send_oldest_queued_turns(
    queue_path: &Path,
    batch: &TurnBatch,
) -> anyhow::Result<SendOutcome> {
    let mut oldest = read_queued_turns(queue_path)?;
    oldest.truncate(batch.turn_limit);
    if oldest.is_empty() {
        return Ok(SendOutcome::NothingQueued);
    }

    let lines = oldest
        .iter()
        .map(|queued| add_submitter(queued, batch.submitter))
        .collect::<anyhow::Result<Vec<_>>>()?;
    post_gzip_jsonl(&GzipJsonlPost {
        url: &batch.endpoint.url,
        bearer_token: &batch.endpoint.ingest_token,
        user_agent: batch.user_agent,
        extra_headers: &[],
        lines: &lines,
    })?;

    let sent_turn_ids: Vec<_> = oldest.into_iter().map(|queued| queued.turn_id).collect();
    remove_queued_turns(queue_path, &sent_turn_ids)?;
    Ok(SendOutcome::Sent {
        turn_count: sent_turn_ids.len(),
    })
}

/// The submitter joins the line only on its way out; the queue never holds it.
fn add_submitter(queued: &QueuedTurn, submitter: &SubmitterId) -> anyhow::Result<String> {
    let mut line: Value =
        serde_json::from_str(&queued.line).context("a queued helm turn is not JSON")?;
    let fields = line
        .as_object_mut()
        .context("a queued helm turn is not a JSON object")?;

    fields.insert(
        SUBMITTER_FIELD.to_string(),
        Value::String(submitter.as_str().to_string()),
    );
    Ok(line.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    use flate2::read::GzDecoder;

    use super::*;
    use crate::feedback::helm::day::EpochDay;
    use crate::feedback::helm::id::SessionId;
    use crate::feedback::helm::queue::append_queued_turn;
    use crate::feedback::helm::redact::redact_utterance;
    use crate::feedback::helm::turn::{
        InputTurn, Judgement, RecordedMode, SessionContext, TurnEvent, TurnPosition, TurnRecord,
        TurnSettings,
    };

    const QUEUE_TURN_LIMIT: usize = 100;

    struct ReceivedRequest {
        head: String,
        lines: Vec<Value>,
    }

    fn queue_turn(queue_path: &Path, utterance: &str) {
        let record = TurnRecord::new(
            SessionContext {
                session_id: SessionId::generate(),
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
        );
        append_queued_turn(queue_path, &record, QUEUE_TURN_LIMIT).expect("append");
    }

    fn queued_utterances(queue_path: &Path) -> Vec<String> {
        read_queued_turns(queue_path)
            .expect("read")
            .into_iter()
            .filter_map(|queued| queued.utterance)
            .collect()
    }

    /// Answers one request with `status_line` and hands back what it received.
    fn serve_one_request(status_line: &'static str) -> (TurnEndpoint, JoinHandle<ReceivedRequest>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");

        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream);

            let mut head = String::new();
            let mut content_length = 0;
            loop {
                let mut header_line = String::new();
                reader.read_line(&mut header_line).expect("header");
                if header_line.trim().is_empty() {
                    break;
                }
                if let Some(length) = header_line
                    .to_ascii_lowercase()
                    .strip_prefix("content-length:")
                {
                    content_length = length.trim().parse().expect("length");
                }
                head.push_str(&header_line);
            }

            let mut body = vec![0; content_length];
            reader.read_exact(&mut body).expect("body");
            let mut text = String::new();
            GzDecoder::new(body.as_slice())
                .read_to_string(&mut text)
                .expect("gunzip");

            let response = format!("HTTP/1.1 {status_line}\r\nContent-Length: 0\r\n\r\n");
            reader
                .into_inner()
                .write_all(response.as_bytes())
                .expect("respond");

            ReceivedRequest {
                head,
                lines: text
                    .lines()
                    .map(|line| serde_json::from_str(line).expect("json"))
                    .collect(),
            }
        });

        let endpoint = TurnEndpoint::new(&format!("http://{address}"), "ingest-key");
        (endpoint, server)
    }

    fn batch<'a>(
        endpoint: &'a TurnEndpoint,
        submitter: &'a SubmitterId,
        turn_limit: usize,
    ) -> TurnBatch<'a> {
        TurnBatch {
            endpoint,
            submitter,
            user_agent: "ThylloreHelm/test",
            turn_limit,
        }
    }

    #[test]
    fn the_turns_path_is_appended_once() {
        let with_path = TurnEndpoint::new("https://example.invalid/v1/turns", "key");

        assert_eq!(with_path.url(), "https://example.invalid/v1/turns");
        assert_eq!(
            TurnEndpoint::new("https://example.invalid", "key"),
            with_path
        );
        assert_eq!(
            TurnEndpoint::new("https://example.invalid/ ", "key"),
            with_path
        );
    }

    #[test]
    fn an_empty_queue_sends_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let endpoint = TurnEndpoint::new("http://example.invalid", "key");
        let submitter = SubmitterId::generate();

        let outcome = send_oldest_queued_turns(
            &dir.path().join("queue.jsonl"),
            &batch(&endpoint, &submitter, 50),
        )
        .expect("send");

        assert_eq!(outcome, SendOutcome::NothingQueued);
    }

    #[test]
    fn accepted_turns_leave_the_queue_and_carry_the_submitter_only_on_the_wire() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        for utterance in ["first", "second", "third"] {
            queue_turn(&queue_path, utterance);
        }
        let queued_before = std::fs::read_to_string(&queue_path).expect("read");
        let submitter = SubmitterId::generate();
        let (endpoint, server) = serve_one_request("204 No Content");

        let outcome =
            send_oldest_queued_turns(&queue_path, &batch(&endpoint, &submitter, 2)).expect("send");

        let received = server.join().expect("server");
        assert_eq!(outcome, SendOutcome::Sent { turn_count: 2 });
        assert_eq!(queued_utterances(&queue_path), ["third"]);
        assert!(!queued_before.contains(SUBMITTER_FIELD));
        assert!(received.head.starts_with("POST /v1/turns "));
        assert!(received.head.contains("Bearer ingest-key"));
        assert!(received.head.contains("ThylloreHelm/test"));
        assert_eq!(received.lines.len(), 2);
        assert_eq!(received.lines[0]["utterance"], "first");
        assert_eq!(received.lines[1]["utterance"], "second");
        for line in &received.lines {
            assert_eq!(line[SUBMITTER_FIELD], submitter.as_str());
        }
    }

    /// Run by src/ml/worker/helm/test_local_e2e.sh against a local workerd.
    #[test]
    #[ignore = "needs a running worker"]
    fn queued_turns_reach_a_local_worker() {
        let worker_url = std::env::var("THYLLORE_HELM_E2E_ENDPOINT").expect("endpoint");
        let ingest_token = std::env::var("THYLLORE_HELM_E2E_INGEST_TOKEN").expect("token");
        let endpoint = TurnEndpoint::new(&worker_url, ingest_token);
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        queue_turn(&queue_path, "play");
        queue_turn(&queue_path, "stop");
        let submitter = SubmitterId::generate();

        let outcome =
            send_oldest_queued_turns(&queue_path, &batch(&endpoint, &submitter, 50)).expect("send");

        assert_eq!(outcome, SendOutcome::Sent { turn_count: 2 });
        assert!(queued_utterances(&queue_path).is_empty());
    }

    #[test]
    fn refused_turns_stay_in_the_queue() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        queue_turn(&queue_path, "kept");
        let submitter = SubmitterId::generate();
        let (endpoint, server) = serve_one_request("429 Too Many Requests");

        let sent = send_oldest_queued_turns(&queue_path, &batch(&endpoint, &submitter, 50));

        server.join().expect("server");
        assert!(sent.is_err());
        assert_eq!(queued_utterances(&queue_path), ["kept"]);
    }

    #[test]
    fn turns_are_not_sent_to_a_remote_http_endpoint() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        queue_turn(&queue_path, "kept");
        let endpoint = TurnEndpoint::new("http://example.invalid", "key");
        let submitter = SubmitterId::generate();

        let sent = send_oldest_queued_turns(&queue_path, &batch(&endpoint, &submitter, 50));

        assert!(sent
            .expect_err("refused")
            .to_string()
            .contains("not loopback"));
        assert_eq!(queued_utterances(&queue_path), ["kept"]);
    }
}
