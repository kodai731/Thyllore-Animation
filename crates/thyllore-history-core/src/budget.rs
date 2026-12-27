use std::ops::Add;

/// Memory only the history keeps alive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeldBytes {
    pub cpu: u64,
    pub gpu: u64,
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

    pub fn allows(&self, entry_count: usize, held: HeldBytes) -> bool {
        let fits_cpu = self.cpu_bytes.map_or(true, |limit| held.cpu <= limit);
        let fits_gpu = self.gpu_bytes.map_or(true, |limit| held.gpu <= limit);

        entry_count <= self.max_entries && fits_cpu && fits_gpu
    }
}
