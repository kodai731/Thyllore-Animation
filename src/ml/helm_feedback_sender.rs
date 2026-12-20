use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use thyllore_ml_core::feedback::helm::{
    count_queued_turns, send_oldest_queued_turns, EpochDay, HelmFeedbackLimits, RetryBackoff,
    SendOutcome, SubmitterId, TurnBatch, TurnEndpoint,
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

/// What the sender thread last achieved, for the settings window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SendReport {
    pub last_sent: Option<SentTurns>,
    pub last_failure: Option<String>,
}

pub struct HelmFeedbackSenderStart {
    pub endpoint: TurnEndpoint,
    pub queue_path: PathBuf,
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
    report: Arc<Mutex<SendReport>>,
}

impl HelmFeedbackSenderHandle {
    pub fn spawn(start: HelmFeedbackSenderStart) -> std::io::Result<Self> {
        let report = Arc::new(Mutex::new(SendReport::default()));
        let thread_report = Arc::clone(&report);
        let (wake_sender, wake_receiver) = mpsc::channel();

        let join_handle = thread::Builder::new()
            .name("helm-feedback".to_string())
            .spawn(move || run_sender_loop(start, wake_receiver, thread_report))?;

        Ok(Self {
            wake_sender: Some(wake_sender),
            join_handle: Some(join_handle),
            report,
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

    /// Ends the thread without sending what is still queued.
    pub fn stop_without_sending(mut self) {
        self.wake_sender.take();
        self.join_thread();
    }

    fn join_thread(&mut self) {
        if let Some(join_handle) = self.join_handle.take() {
            let _ = join_handle.join();
        }
    }
}

impl Drop for HelmFeedbackSenderHandle {
    fn drop(&mut self) {
        if let Some(wake_sender) = self.wake_sender.take() {
            let _ = wake_sender.send(Wake::FlushAndStop);
        }
        self.join_thread();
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

    fn record_success(&mut self) {
        self.backoff.record_success();
        self.not_before = None;
    }

    fn record_failure(&mut self, now: Instant) {
        self.backoff.record_failure();
        self.not_before = Some(now + self.backoff.delay());
    }
}

fn run_sender_loop(
    start: HelmFeedbackSenderStart,
    wake_receiver: mpsc::Receiver<Wake>,
    report: Arc<Mutex<SendReport>>,
) {
    let mut schedule = RetrySchedule::new(&start.limits);
    let mut submitter = start.submitter.clone();
    send_every_queued_turn(&start, &submitter, &mut schedule, &report);

    while let Ok(wake) = wake_receiver.recv() {
        match wake {
            Wake::TurnQueued(current_submitter) => {
                submitter = current_submitter;
                if has_full_batch(&start) {
                    send_every_queued_turn(&start, &submitter, &mut schedule, &report);
                }
            }
            Wake::FlushAndStop => {
                send_every_queued_turn(&start, &submitter, &mut schedule, &report);
                return;
            }
        }
    }
}

fn has_full_batch(start: &HelmFeedbackSenderStart) -> bool {
    count_queued_turns(&start.queue_path).is_ok_and(|queued| queued >= start.limits.send_batch_size)
}

fn send_every_queued_turn(
    start: &HelmFeedbackSenderStart,
    submitter: &SubmitterId,
    schedule: &mut RetrySchedule,
    report: &Mutex<SendReport>,
) {
    if schedule.is_waiting(Instant::now()) {
        return;
    }
    let batch = TurnBatch {
        endpoint: &start.endpoint,
        submitter,
        user_agent: USER_AGENT,
        turn_limit: start.limits.send_batch_size,
    };

    loop {
        match send_oldest_queued_turns(&start.queue_path, &batch) {
            Ok(SendOutcome::NothingQueued) => return,
            Ok(SendOutcome::Sent { turn_count }) => {
                schedule.record_success();
                record_sent_turns(report, turn_count);
            }
            Ok(SendOutcome::Discarded { turn_count }) => {
                let reason = format!("{turn_count} turns refused for good and discarded");
                log_warn!("helm feedback: {}", reason);
                lock_report(report).last_failure = Some(reason);
            }
            Err(e) => {
                let reason = describe_send_failure(&e);
                log_warn!("helm feedback: turns not sent: {}", reason);
                schedule.record_failure(Instant::now());
                lock_report(report).last_failure = Some(reason);
                return;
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
    use super::*;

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
            last_failure: Some("HTTP 429".to_string()),
        });

        record_sent_turns(&report, 50);
        record_sent_turns(&report, 3);

        let report = lock_report(&report);
        assert_eq!(report.last_sent.map(|sent| sent.turn_count), Some(53));
        assert_eq!(report.last_failure, None);
    }
}
