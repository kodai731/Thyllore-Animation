use std::time::Instant;

/// What a request waiting for the generation server has seen of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerWait {
    /// When the last answered check found no ready server; `None` while a check waits for its answer.
    pub last_status_check: Option<Instant>,
    /// Since when no status check has reached the server.
    pub unreachable_since: Option<Instant>,
}
