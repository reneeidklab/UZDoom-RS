
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub struct Diagnostics {
    total_ticks: AtomicU64,
}

impl Diagnostics {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tick(&self) {
        self.total_ticks.fetch_add(1, Ordering::Relaxed);
    }

    pub fn get_total_ticks(&self) -> u64 {
        self.total_ticks.load(Ordering::Relaxed)
    }
}
