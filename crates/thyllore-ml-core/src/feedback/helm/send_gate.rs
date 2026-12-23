use std::sync::atomic::{AtomicBool, Ordering};

/// What the queue's editor tells its sender: once a stop is requested no further request starts.
#[derive(Default)]
pub struct SendGate {
    stop_requested: AtomicBool,
}

impl SendGate {
    pub fn request_stop(&self) {
        self.stop_requested.store(true, Ordering::Relaxed);
    }

    pub fn is_stop_requested(&self) -> bool {
        self.stop_requested.load(Ordering::Relaxed)
    }
}
