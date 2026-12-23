use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use thyllore_ml_core::feedback::helm::{
    count_queued_turns, is_consent_stored_as_granted, send_oldest_queued_turns, EpochDay,
    HelmFeedbackLimits, RetryBackoff, SendGate, SendOutcome, SubmitterId, TurnBatch, TurnEndpoint,
};
use thyllore_ml_core::feedback::{describe_send_failure, mask_text, unmask_text};

pub const HELM_FEEDBACK_ENDPOINT_ENV: &str = "THYLLORE_HELM_FEEDBACK_ENDPOINT";
pub const HELM_INGEST_TOKEN_ENV: &str = "THYLLORE_HELM_INGEST_TOKEN";

const USER_AGENT: &str = concat!("ThylloreHelm/", env!("CARGO_PKG_VERSION"));

/// The value a variable had when the engine was built, stored masked in the binary.
macro_rules! read_masked_build_value {
    ($variable:literal) => {{
        const PLAIN: Option<&str> = option_env!($variable);
        const LENGTH: usize = match PLAIN {
            Some(plain) => plain.len(),
            None => 0,
        };
        const MASKED: Option<[u8; LENGTH]> = match PLAIN {
            Some(plain) => Some(mask_text(plain)),
            None => None,
        };

        MASKED.as_ref().and_then(|masked| unmask_text(masked))
    }};
}

/// The address and key of the helm ingest worker as one source gives them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointSource {
    pub worker_url: Option<String>,
    pub ingest_token: Option<String>,
}

impl EndpointSource {
    pub fn from_process_environment() -> Self {
        Self {
            worker_url: std::env::var(HELM_FEEDBACK_ENDPOINT_ENV).ok(),
            ingest_token: std::env::var(HELM_INGEST_TOKEN_ENV).ok(),
        }
    }

    pub fn from_build_environment() -> Self {
        Self {
            worker_url: read_masked_build_value!("THYLLORE_HELM_FEEDBACK_ENDPOINT"),
            ingest_token: read_masked_build_value!("THYLLORE_HELM_INGEST_TOKEN"),
        }
    }

    fn to_endpoint(&self) -> Option<TurnEndpoint> {
        let worker_url = self.worker_url.as_deref().map(str::trim)?;
        let ingest_token = self.ingest_token.as_deref().map(str::trim)?;
        if worker_url.is_empty() || ingest_token.is_empty() {
            return None;
        }
        Some(TurnEndpoint::new(worker_url, ingest_token))
    }
}

/// The running process decides before the build does; a source counts only with both values.
pub fn resolve_turn_endpoint(
    process: &EndpointSource,
    build: &EndpointSource,
) -> Option<TurnEndpoint> {
    process.to_endpoint().or_else(|| build.to_endpoint())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SentTurns {
    pub day: EpochDay,
    pub turn_count: usize,
}

/// How the latest send that did not deliver its turns ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendFailure {
    /// The turns stay queued and are sent again.
    RetryPending { reason: String },
    /// The endpoint will never accept the turns, so they left the queue unsent.
    Discarded { turn_count: usize },
}

/// What the sender thread last achieved, for the settings window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SendReport {
    pub last_sent: Option<SentTurns>,
    pub last_failure: Option<SendFailure>,
}

pub struct HelmFeedbackSenderStart {
    pub endpoint: TurnEndpoint,
    pub queue_path: PathBuf,
    pub consent_path: PathBuf,
    pub limits: HelmFeedbackLimits,
    pub submitter: SubmitterId,
}

enum Wake {
    TurnQueued(SubmitterId),
    FlushAndStop,
}

/// The thread that sends the queue file. It starts by sending what an earlier run left.
pub struct HelmFeedbackSenderHandle {
    wake_sender: Option<mpsc::Sender<Wake>>,
    join_handle: Option<thread::JoinHandle<()>>,
    thread_ended: mpsc::Receiver<()>,
    exit_wait: Duration,
    report: Arc<Mutex<SendReport>>,
    gate: Arc<SendGate>,
}

impl HelmFeedbackSenderHandle {
    pub fn spawn(start: HelmFeedbackSenderStart) -> std::io::Result<Self> {
        let report = Arc::new(Mutex::new(SendReport::default()));
        let gate = Arc::new(SendGate::default());
        let exit_wait = Duration::from_secs(start.limits.send_exit_wait_seconds);
        let (wake_sender, wake_receiver) = mpsc::channel();
        let (thread_end_sender, thread_ended) = mpsc::channel();

        let sender_loop = SenderLoop {
            schedule: RetrySchedule::new(&start.limits),
            submitter: start.submitter.clone(),
            start,
            report: Arc::clone(&report),
            gate: Arc::clone(&gate),
        };
        let join_handle = thread::Builder::new()
            .name("helm-feedback".to_string())
            .spawn(move || {
                sender_loop.run(&wake_receiver);
                drop(thread_end_sender);
            })?;

        Ok(Self {
            wake_sender: Some(wake_sender),
            join_handle: Some(join_handle),
            thread_ended,
            exit_wait,
            report,
            gate,
        })
    }

    pub fn notify_turn_queued(&self, submitter: SubmitterId) {
        if let Some(wake_sender) = &self.wake_sender {
            let _ = wake_sender.send(Wake::TurnQueued(submitter));
        }
    }

    pub fn report(&self) -> SendReport {
        lock_report(&self.report).clone()
    }

    /// Starts no further request and leaves the thread to end by itself, after the request
    /// already on its way.
    pub fn stop_without_sending(mut self) {
        self.gate.request_stop();
        self.wake_sender.take();
    }

    fn join_thread(&mut self) {
        if let Some(join_handle) = self.join_handle.take() {
            let _ = join_handle.join();
        }
    }
}

/// The queued turns get `exit_wait` to leave; what is still queued then goes out at the next start.
impl Drop for HelmFeedbackSenderHandle {
    fn drop(&mut self) {
        let Some(wake_sender) = self.wake_sender.take() else {
            return;
        };
        let _ = wake_sender.send(Wake::FlushAndStop);

        match self.thread_ended.recv_timeout(self.exit_wait) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => self.join_thread(),
            Err(mpsc::RecvTimeoutError::Timeout) => self.gate.request_stop(),
        }
    }
}

fn lock_report(report: &Mutex<SendReport>) -> MutexGuard<'_, SendReport> {
    report
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// When the next send may start after the failures so far.
struct RetrySchedule {
    backoff: RetryBackoff,
    not_before: Option<Instant>,
}

impl RetrySchedule {
    fn new(limits: &HelmFeedbackLimits) -> Self {
        Self {
            backoff: RetryBackoff::new(
                Duration::from_secs(limits.send_retry_first_seconds),
                Duration::from_secs(limits.send_retry_longest_seconds),
            ),
            not_before: None,
        }
    }

    fn is_waiting(&self, now: Instant) -> bool {
        self.not_before.is_some_and(|not_before| now < not_before)
    }

    fn record_attempt(&mut self) {
        self.not_before = None;
    }

    fn record_success(&mut self) {
        self.backoff.record_success();
        self.not_before = None;
    }

    fn record_failure(&mut self, now: Instant) {
        self.backoff.record_failure();
        self.not_before = Some(now + self.backoff.delay());
    }
}

/// What ends the thread's wait.
enum Awaited {
    Wake(Wake),
    RetryDue,
    HandleGone,
}

fn await_wake_or_retry(wake_receiver: &mpsc::Receiver<Wake>, retry_at: Option<Instant>) -> Awaited {
    let Some(retry_at) = retry_at else {
        return wake_receiver
            .recv()
            .map_or(Awaited::HandleGone, Awaited::Wake);
    };

    let time_until_retry = retry_at.saturating_duration_since(Instant::now());
    match wake_receiver.recv_timeout(time_until_retry) {
        Ok(wake) => Awaited::Wake(wake),
        Err(mpsc::RecvTimeoutError::Timeout) => Awaited::RetryDue,
        Err(mpsc::RecvTimeoutError::Disconnected) => Awaited::HandleGone,
    }
}

struct SenderLoop {
    start: HelmFeedbackSenderStart,
    submitter: SubmitterId,
    schedule: RetrySchedule,
    report: Arc<Mutex<SendReport>>,
    gate: Arc<SendGate>,
}

impl SenderLoop {
    fn run(mut self, wake_receiver: &mpsc::Receiver<Wake>) {
        self.send_every_queued_turn();

        while !self.gate.is_stop_requested() {
            match await_wake_or_retry(wake_receiver, self.schedule.not_before) {
                Awaited::Wake(Wake::TurnQueued(current_submitter)) => {
                    self.submitter = current_submitter;
                    if self.has_full_batch() {
                        self.send_every_queued_turn();
                    }
                }
                Awaited::RetryDue => self.send_every_queued_turn(),
                Awaited::Wake(Wake::FlushAndStop) => {
                    self.send_every_queued_turn();
                    return;
                }
                Awaited::HandleGone => return,
            }
        }
    }

    fn has_full_batch(&self) -> bool {
        count_queued_turns(&self.start.queue_path)
            .is_ok_and(|queued| queued >= self.start.limits.send_batch_size)
    }

    fn send_every_queued_turn(&mut self) {
        if self.schedule.is_waiting(Instant::now()) {
            return;
        }
        self.schedule.record_attempt();

        loop {
            if !is_consent_stored_as_granted(&self.start.consent_path) {
                return;
            }
            let batch = TurnBatch {
                endpoint: &self.start.endpoint,
                submitter: &self.submitter,
                user_agent: USER_AGENT,
                turn_limit: self.start.limits.send_batch_size,
            };

            match send_oldest_queued_turns(&self.start.queue_path, &batch, &self.gate) {
                Ok(
                    SendOutcome::NothingQueued
                    | SendOutcome::Stopped
                    | SendOutcome::SentByAnotherSender,
                ) => return,
                Ok(SendOutcome::Sent { turn_count }) => {
                    self.schedule.record_success();
                    record_sent_turns(&self.report, turn_count);
                }
                Ok(SendOutcome::Discarded { turn_count }) => {
                    log_warn!(
                        "helm feedback: {} turns refused for good and discarded",
                        turn_count
                    );
                    lock_report(&self.report).last_failure =
                        Some(SendFailure::Discarded { turn_count });
                }
                Err(e) => {
                    let reason = describe_send_failure(&e);
                    log_warn!("helm feedback: turns not sent: {}", reason);
                    self.schedule.record_failure(Instant::now());
                    lock_report(&self.report).last_failure =
                        Some(SendFailure::RetryPending { reason });
                    return;
                }
            }
        }
    }
}

fn record_sent_turns(report: &Mutex<SendReport>, turn_count: usize) {
    let today = EpochDay::today();
    let mut report = lock_report(report);

    let sent_earlier_today = report
        .last_sent
        .filter(|sent| sent.day == today)
        .map_or(0, |sent| sent.turn_count);
    report.last_sent = Some(SentTurns {
        day: today,
        turn_count: sent_earlier_today + turn_count,
    });
    report.last_failure = None;
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use thyllore_ml_core::feedback::helm::{
        append_queued_turn, clear_queue, grant_consent, read_queued_turns, redact_utterance,
        withdraw_consent, HelmConsent, InputOrigin, InputTurn, Judgement, RecordedMode,
        SessionContext, SessionId, TurnEvent, TurnPosition, TurnRecord, TurnSettings,
    };

    use super::*;

    const ANSWER_DELAY: Duration = Duration::from_millis(200);
    const WAIT_LIMIT: Duration = Duration::from_secs(10);

    fn queue_turn(queue_path: &Path) {
        let record = TurnRecord::new(
            SessionContext {
                session_id: SessionId::generate(),
                origin: InputOrigin::Automated,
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
                utterance: redact_utterance("play", &[], 512),
                judgement: Judgement::Unavailable,
            }),
        );
        append_queued_turn(queue_path, &record, 100).expect("append");
    }

    fn count_turns(queue_path: &Path) -> usize {
        read_queued_turns(queue_path).expect("read").len()
    }

    /// Answers the requests with the status lines in order, each after a delay, and counts them.
    fn serve_delayed_answers(
        status_lines: &'static [&'static str],
    ) -> (TurnEndpoint, Arc<AtomicUsize>, mpsc::Receiver<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        let received_count = Arc::new(AtomicUsize::new(0));
        let server_count = Arc::clone(&received_count);
        let (received_sender, received_receiver) = mpsc::channel();

        thread::spawn(move || {
            for status_line in status_lines {
                let (stream, _) = listener.accept().expect("accept");
                let mut reader = BufReader::new(stream);
                read_request(&mut reader);
                server_count.fetch_add(1, Ordering::SeqCst);
                let _ = received_sender.send(());

                thread::sleep(ANSWER_DELAY);
                let response = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                reader
                    .into_inner()
                    .write_all(response.as_bytes())
                    .expect("respond");
            }
            let _ = listener.accept();
            server_count.fetch_add(1, Ordering::SeqCst);
        });

        let endpoint = TurnEndpoint::new(&format!("http://{address}"), "ingest-key");
        (endpoint, received_count, received_receiver)
    }

    fn read_request(reader: &mut BufReader<std::net::TcpStream>) {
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
        }

        let mut body = vec![0; content_length];
        reader.read_exact(&mut body).expect("body");
    }

    fn consent_path_beside(queue_path: &Path) -> PathBuf {
        queue_path.with_file_name("consent.json")
    }

    /// The sender of an engine whose consent is stored as granted.
    fn sender_start(
        endpoint: TurnEndpoint,
        queue_path: &Path,
        limits: HelmFeedbackLimits,
    ) -> HelmFeedbackSenderStart {
        let consent_path = consent_path_beside(queue_path);
        grant_consent(&mut HelmConsent::default(), &consent_path).expect("grant");

        HelmFeedbackSenderStart {
            endpoint,
            queue_path: queue_path.to_path_buf(),
            consent_path,
            limits,
            submitter: SubmitterId::generate(),
        }
    }

    fn stop_and_await_thread(mut sender: HelmFeedbackSenderHandle) {
        let join_handle = sender.join_handle.take().expect("thread");
        sender.stop_without_sending();
        join_handle.join().expect("joined");
    }

    #[test]
    fn a_stop_ends_the_sending_after_the_request_on_its_way() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        for _ in 0..3 {
            queue_turn(&queue_path);
        }
        let limits = HelmFeedbackLimits {
            send_batch_size: 1,
            ..HelmFeedbackLimits::default()
        };
        let (endpoint, received_count, received) =
            serve_delayed_answers(&["204 No Content", "204 No Content", "204 No Content"]);
        let sender = HelmFeedbackSenderHandle::spawn(sender_start(endpoint, &queue_path, limits))
            .expect("spawn");

        received.recv_timeout(WAIT_LIMIT).expect("first request");
        stop_and_await_thread(sender);

        assert_eq!(received_count.load(Ordering::SeqCst), 1);
        assert_eq!(count_turns(&queue_path), 2);
    }

    #[test]
    fn a_stop_does_not_wait_for_the_request_on_its_way() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        queue_turn(&queue_path);
        let (endpoint, _, received) = serve_delayed_answers(&["204 No Content"]);
        let sender = HelmFeedbackSenderHandle::spawn(sender_start(
            endpoint,
            &queue_path,
            HelmFeedbackLimits::default(),
        ))
        .expect("spawn");

        received.recv_timeout(WAIT_LIMIT).expect("first request");
        let stop_began = Instant::now();
        sender.stop_without_sending();

        assert!(stop_began.elapsed() < ANSWER_DELAY);
    }

    #[test]
    fn nothing_is_sent_once_the_stored_consent_is_withdrawn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        let limits = HelmFeedbackLimits {
            send_batch_size: 1,
            ..HelmFeedbackLimits::default()
        };
        let (endpoint, received_count, _) = serve_delayed_answers(&["204 No Content"]);
        let start = sender_start(endpoint, &queue_path, limits);
        let submitter = start.submitter.clone();
        let sender = HelmFeedbackSenderHandle::spawn(start).expect("spawn");

        let mut consent_of_another_engine = HelmConsent::default();
        withdraw_consent(
            &mut consent_of_another_engine,
            &consent_path_beside(&queue_path),
            &queue_path,
        )
        .expect("withdraw");
        queue_turn(&queue_path);
        sender.notify_turn_queued(submitter);
        drop(sender);

        assert_eq!(received_count.load(Ordering::SeqCst), 0);
        assert_eq!(count_turns(&queue_path), 1);
    }

    #[test]
    fn a_stop_ends_a_refused_batch_before_its_older_half_is_sent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        for _ in 0..4 {
            queue_turn(&queue_path);
        }
        let (endpoint, received_count, received) =
            serve_delayed_answers(&["400 Bad Request", "400 Bad Request", "400 Bad Request"]);
        let sender = HelmFeedbackSenderHandle::spawn(sender_start(
            endpoint,
            &queue_path,
            HelmFeedbackLimits::default(),
        ))
        .expect("spawn");

        received.recv_timeout(WAIT_LIMIT).expect("first request");
        stop_and_await_thread(sender);

        assert_eq!(received_count.load(Ordering::SeqCst), 1);
        assert_eq!(count_turns(&queue_path), 4);
    }

    #[test]
    fn a_turn_removed_while_a_request_is_on_its_way_is_not_in_the_next_request() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        for _ in 0..4 {
            queue_turn(&queue_path);
        }
        let (endpoint, received_count, received) =
            serve_delayed_answers(&["400 Bad Request", "204 No Content"]);
        let sender = HelmFeedbackSenderHandle::spawn(sender_start(
            endpoint,
            &queue_path,
            HelmFeedbackLimits::default(),
        ))
        .expect("spawn");

        received.recv_timeout(WAIT_LIMIT).expect("first request");
        clear_queue(&queue_path).expect("clear");
        thread::sleep(ANSWER_DELAY * 2);
        stop_and_await_thread(sender);

        assert_eq!(received_count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_exit_does_not_wait_for_a_request_beyond_its_limit() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        queue_turn(&queue_path);
        let limits = HelmFeedbackLimits {
            send_exit_wait_seconds: 0,
            ..HelmFeedbackLimits::default()
        };
        let (endpoint, _, received) = serve_delayed_answers(&["204 No Content"]);
        let sender = HelmFeedbackSenderHandle::spawn(sender_start(endpoint, &queue_path, limits))
            .expect("spawn");

        received.recv_timeout(WAIT_LIMIT).expect("first request");
        drop(sender);

        assert_eq!(count_turns(&queue_path), 1);
    }

    #[test]
    fn a_failed_send_is_tried_again_when_its_wait_ends_without_a_new_turn() {
        let dir = tempfile::tempdir().expect("tempdir");
        let queue_path = dir.path().join("queue.jsonl");
        queue_turn(&queue_path);
        let limits = HelmFeedbackLimits {
            send_retry_first_seconds: 1,
            ..HelmFeedbackLimits::default()
        };
        let (endpoint, _, received) =
            serve_delayed_answers(&["429 Too Many Requests", "204 No Content"]);
        let sender = HelmFeedbackSenderHandle::spawn(sender_start(endpoint, &queue_path, limits))
            .expect("spawn");

        received.recv_timeout(WAIT_LIMIT).expect("first request");
        received.recv_timeout(WAIT_LIMIT).expect("second request");
        stop_and_await_thread(sender);

        assert_eq!(count_turns(&queue_path), 0);
    }

    fn source(worker_url: Option<&str>, ingest_token: Option<&str>) -> EndpointSource {
        EndpointSource {
            worker_url: worker_url.map(str::to_string),
            ingest_token: ingest_token.map(str::to_string),
        }
    }

    #[test]
    fn without_any_source_there_is_no_endpoint() {
        let absent = EndpointSource::default();
        assert_eq!(resolve_turn_endpoint(&absent, &absent), None);
    }

    #[test]
    fn the_process_environment_wins_over_the_build() {
        let process = source(Some("https://process.example.invalid"), Some("process-key"));
        let build = source(Some("https://build.example.invalid"), Some("build-key"));

        assert_eq!(
            resolve_turn_endpoint(&process, &build),
            Some(TurnEndpoint::new(
                "https://process.example.invalid",
                "process-key"
            ))
        );
    }

    #[test]
    fn a_source_with_only_one_value_is_passed_over() {
        let address_only = source(Some("https://process.example.invalid"), None);
        let blank_key = source(Some("https://process.example.invalid"), Some("  "));
        let build = source(Some("https://build.example.invalid"), Some("build-key"));
        let built_endpoint = TurnEndpoint::new("https://build.example.invalid", "build-key");

        assert_eq!(
            resolve_turn_endpoint(&address_only, &build),
            Some(built_endpoint.clone())
        );
        assert_eq!(
            resolve_turn_endpoint(&blank_key, &build),
            Some(built_endpoint)
        );
        assert_eq!(
            resolve_turn_endpoint(&address_only, &EndpointSource::default()),
            None
        );
    }

    #[test]
    fn a_failure_makes_the_schedule_wait_and_a_success_ends_the_wait() {
        let mut schedule = RetrySchedule::new(&HelmFeedbackLimits::default());
        let now = Instant::now();
        assert!(!schedule.is_waiting(now));

        schedule.record_failure(now);
        assert!(schedule.is_waiting(now));

        schedule.record_success();
        assert!(!schedule.is_waiting(now));
    }

    #[test]
    fn turns_sent_on_one_day_add_up() {
        let report = Mutex::new(SendReport {
            last_sent: None,
            last_failure: Some(SendFailure::RetryPending {
                reason: "HTTP 429".to_string(),
            }),
        });

        record_sent_turns(&report, 50);
        record_sent_turns(&report, 3);

        let report = lock_report(&report);
        assert_eq!(report.last_sent.map(|sent| sent.turn_count), Some(53));
        assert_eq!(report.last_failure, None);
    }
}
