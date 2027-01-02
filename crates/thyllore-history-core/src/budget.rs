use std::ops::Add;

/// Memory only the history keeps alive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldBytes {
    pub cpu: u64,
    pub gpu: u64,
}

impl HeldBytes {
    /// Whether releasing this much lowers a memory `excess`.
    pub fn lowers(&self, excess: HeldBytes) -> bool {
        (excess.cpu > 0 && self.cpu > 0) || (excess.gpu > 0 && self.gpu > 0)
    }
}

impl Add for HeldBytes {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            cpu: self.cpu + other.cpu,
            gpu: self.gpu + other.gpu,
        }
    }
}

impl std::iter::Sum for HeldBytes {
    fn sum<Held: Iterator<Item = Self>>(held: Held) -> Self {
        held.fold(Self::default(), Add::add)
    }
}

/// `None` leaves that memory unbounded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryBudget {
    pub max_entries: usize,
    pub cpu_bytes: Option<u64>,
    pub gpu_bytes: Option<u64>,
}

impl HistoryBudget {
    pub fn of_entries(max_entries: usize) -> Self {
        Self {
            max_entries,
            cpu_bytes: None,
            gpu_bytes: None,
        }
    }

    /// What `held` has over the memory limits; zero where it fits.
    pub fn excess_of(&self, held: HeldBytes) -> HeldBytes {
        let over = |held_bytes: u64, limit: Option<u64>| {
            limit.map_or(0, |limit| held_bytes.saturating_sub(limit))
        };

        HeldBytes {
            cpu: over(held.cpu, self.cpu_bytes),
            gpu: over(held.gpu, self.gpu_bytes),
        }
    }
}
