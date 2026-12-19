use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const SECONDS_PER_DAY: u64 = 86_400;

/// A UTC calendar day, counted from 1970-01-01.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EpochDay(u64);

impl EpochDay {
    pub fn from_unix_seconds(unix_seconds: u64) -> Self {
        Self(unix_seconds / SECONDS_PER_DAY)
    }

    pub fn today() -> Self {
        let unix_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or_default();
        Self::from_unix_seconds(unix_seconds)
    }

    pub fn days_since(self, earlier: EpochDay) -> u64 {
        self.0.saturating_sub(earlier.0)
    }

    /// The day as the decimal number `yyyymmdd`.
    pub fn calendar_number(self) -> u32 {
        // Howard Hinnant, "chrono-Compatible Low-Level Date Algorithms", civil_from_days.
        let shifted = self.0 + 719_468;
        let era = shifted / 146_097;
        let day_of_era = shifted - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted_month = (5 * day_of_year + 2) / 153;

        let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
        let month = if shifted_month < 10 {
            shifted_month + 3
        } else {
            shifted_month - 9
        };
        let year = year_of_era + era * 400 + u64::from(month <= 2);

        (year * 10_000 + month * 100 + day) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_epoch_is_the_first_of_january_1970() {
        assert_eq!(EpochDay::from_unix_seconds(0).calendar_number(), 19_700_101);
    }

    #[test]
    fn a_leap_day_keeps_its_date() {
        assert_eq!(
            EpochDay::from_unix_seconds(951_782_400).calendar_number(),
            20_000_229
        );
    }

    #[test]
    fn the_time_of_day_is_dropped() {
        let morning = EpochDay::from_unix_seconds(1_752_192_000);
        let evening = EpochDay::from_unix_seconds(1_752_192_000 + SECONDS_PER_DAY - 1);

        assert_eq!(morning, evening);
        assert_eq!(morning.calendar_number(), 20_250_711);
    }

    #[test]
    fn days_since_counts_whole_days_and_never_goes_negative() {
        let earlier = EpochDay::from_unix_seconds(0);
        let later = EpochDay::from_unix_seconds(30 * SECONDS_PER_DAY);

        assert_eq!(later.days_since(earlier), 30);
        assert_eq!(earlier.days_since(later), 0);
    }
}
