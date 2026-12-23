use std::time::Duration;

/// The wait before the next send; it doubles with every failure in a row up to a ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RetryBackoff {
    first_delay: Duration,
    longest_delay: Duration,
    failures_in_a_row: u32,
}

impl RetryBackoff {
    pub fn new(first_delay: Duration, longest_delay: Duration) -> Self {
        Self {
            first_delay,
            longest_delay,
            failures_in_a_row: 0,
        }
    }

    pub fn record_success(&mut self) {
        self.failures_in_a_row = 0;
    }

    pub fn record_failure(&mut self) {
        self.failures_in_a_row = self.failures_in_a_row.saturating_add(1);
    }

    pub fn delay(&self) -> Duration {
        let Some(doublings) = self.failures_in_a_row.checked_sub(1) else {
            return Duration::ZERO;
        };

        2_u32
            .checked_pow(doublings)
            .and_then(|factor| self.first_delay.checked_mul(factor))
            .map_or(self.longest_delay, |delay| delay.min(self.longest_delay))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: Duration = Duration::from_secs(30);
    const LONGEST: Duration = Duration::from_secs(100);

    #[test]
    fn there_is_no_wait_before_the_first_failure() {
        assert_eq!(RetryBackoff::new(FIRST, LONGEST).delay(), Duration::ZERO);
    }

    #[test]
    fn the_wait_doubles_with_each_failure_up_to_the_ceiling() {
        let mut backoff = RetryBackoff::new(FIRST, LONGEST);

        backoff.record_failure();
        assert_eq!(backoff.delay(), FIRST);
        backoff.record_failure();
        assert_eq!(backoff.delay(), FIRST * 2);
        backoff.record_failure();
        assert_eq!(backoff.delay(), LONGEST);
    }

    #[test]
    fn many_failures_stay_at_the_ceiling() {
        let mut backoff = RetryBackoff::new(FIRST, LONGEST);
        for _ in 0..200 {
            backoff.record_failure();
        }

        assert_eq!(backoff.delay(), LONGEST);
    }

    #[test]
    fn a_success_removes_the_wait() {
        let mut backoff = RetryBackoff::new(FIRST, LONGEST);
        backoff.record_failure();
        backoff.record_failure();

        backoff.record_success();

        assert_eq!(backoff.delay(), Duration::ZERO);
    }
}
