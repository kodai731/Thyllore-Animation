use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

/// What the queue's editor and its sender agree on: a stop ends the sending before the next
/// request, and an edit waits for the request on its way and holds back the next one.
#[derive(Default)]
pub struct SendGate {
    stop_requested: AtomicBool,
    traffic: Mutex<Traffic>,
    traffic_changed: Condvar,
}

#[derive(Default)]
struct Traffic {
    is_request_on_its_way: bool,
    queue_edit_count: usize,
}

/// Lives from the read of the queue to the removal of what was sent.
#[must_use]
pub struct RequestOnItsWay<'a> {
    gate: &'a SendGate,
}

/// No request starts while this lives.
#[must_use]
pub struct HeldRequests<'a> {
    gate: &'a SendGate,
}

impl SendGate {
    pub fn request_stop(&self) {
        let _traffic = self.lock_traffic();
        self.stop_requested.store(true, Ordering::Relaxed);
        self.traffic_changed.notify_all();
    }

    pub fn is_stop_requested(&self) -> bool {
        self.stop_requested.load(Ordering::Relaxed)
    }

    /// Waits for the queue edits to end; there is no request once a stop was requested.
    pub fn begin_request(&self) -> Option<RequestOnItsWay<'_>> {
        let mut traffic = self.lock_traffic();
        while traffic.queue_edit_count > 0 && !self.is_stop_requested() {
            traffic = self.wait_for_change(traffic);
        }
        if self.is_stop_requested() {
            return None;
        }

        traffic.is_request_on_its_way = true;
        Some(RequestOnItsWay { gate: self })
    }

    /// Waits for the request on its way to end.
    pub fn hold_requests(&self) -> HeldRequests<'_> {
        let mut traffic = self.lock_traffic();
        traffic.queue_edit_count += 1;
        while traffic.is_request_on_its_way {
            traffic = self.wait_for_change(traffic);
        }
        HeldRequests { gate: self }
    }

    fn lock_traffic(&self) -> MutexGuard<'_, Traffic> {
        self.traffic
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn wait_for_change<'a>(&self, traffic: MutexGuard<'a, Traffic>) -> MutexGuard<'a, Traffic> {
        self.traffic_changed
            .wait(traffic)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for RequestOnItsWay<'_> {
    fn drop(&mut self) {
        self.gate.lock_traffic().is_request_on_its_way = false;
        self.gate.traffic_changed.notify_all();
    }
}

impl Drop for HeldRequests<'_> {
    fn drop(&mut self) {
        self.gate.lock_traffic().queue_edit_count -= 1;
        self.gate.traffic_changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    const WAIT_LIMIT: Duration = Duration::from_secs(10);
    const STILL_WAITING_AFTER: Duration = Duration::from_millis(100);

    #[test]
    fn no_request_begins_after_a_stop() {
        let gate = SendGate::default();
        assert!(gate.begin_request().is_some());

        gate.request_stop();

        assert!(gate.begin_request().is_none());
    }

    #[test]
    fn a_hold_waits_for_the_request_on_its_way() {
        let gate = Arc::new(SendGate::default());
        let request = gate.begin_request().expect("request");
        let (held_sender, held_receiver) = mpsc::channel();

        let editor_gate = Arc::clone(&gate);
        let editor = thread::spawn(move || {
            let _held = editor_gate.hold_requests();
            let _ = held_sender.send(());
        });

        assert!(held_receiver.recv_timeout(STILL_WAITING_AFTER).is_err());
        drop(request);
        held_receiver.recv_timeout(WAIT_LIMIT).expect("held");
        editor.join().expect("editor");
    }

    #[test]
    fn a_request_waits_for_the_hold_to_end() {
        let gate = Arc::new(SendGate::default());
        let held = gate.hold_requests();
        let (begun_sender, begun_receiver) = mpsc::channel();

        let sender_gate = Arc::clone(&gate);
        let sender = thread::spawn(move || {
            let _request = sender_gate.begin_request();
            let _ = begun_sender.send(());
        });

        assert!(begun_receiver.recv_timeout(STILL_WAITING_AFTER).is_err());
        drop(held);
        begun_receiver.recv_timeout(WAIT_LIMIT).expect("begun");
        sender.join().expect("sender");
    }
}
