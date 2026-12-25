
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Instant;

const HISTORY_SIZE: usize = 120;

#[derive(Clone, Copy, Debug, Default)]
pub struct TickStatistics {
    pub last_ns: u64,
    pub average_ns: u64,
    pub min_ns: u64,
    pub max_ns: u64,
    pub samples: usize,
}

struct ProfilerState {
    tick_start: Option<Instant>,
    history: VecDeque<u64>,
    total_time_ns: u128,
    min_ns: u64,
    max_ns: u64,
}

pub struct Diagnostics {
    total_ticks: AtomicU64,
    state: Mutex<ProfilerState>,
}

impl Diagnostics {
    pub fn new() -> Self {
        Self {
            total_ticks: AtomicU64::new(0),
            state: Mutex::new(ProfilerState {
                tick_start: None,
                history: VecDeque::with_capacity(HISTORY_SIZE),
                total_time_ns: 0,
                min_ns: u64::MAX,
                max_ns: 0,
            }),
        }
    }

    pub fn begin_tick(&self) {
        let mut state = self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        state.tick_start = Some(Instant::now());
    }

    pub fn end_tick(&self) {
        let mut state = self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let Some(start) = state.tick_start.take() else {
            return;
        };

        let elapsed = start.elapsed().as_nanos();
        let elapsed_ns = elapsed.min(u64::MAX as u128) as u64;

        if state.history.len() == HISTORY_SIZE {
            if let Some(oldest) = state.history.pop_front() {
                state.total_time_ns -= oldest as u128;
            }
        }

        state.history.push_back(elapsed_ns);
        state.total_time_ns += elapsed_ns as u128;

        state.min_ns = state.min_ns.min(elapsed_ns);
        state.max_ns = state.max_ns.max(elapsed_ns);

        self.total_ticks.fetch_add(1, Ordering::Relaxed);
    }

    pub fn tick(&self) {
        self.total_ticks.fetch_add(1, Ordering::Relaxed);
    }

    pub fn get_total_ticks(&self) -> u64 {
        self.total_ticks.load(Ordering::Relaxed)
    }

    pub fn get_tick_statistics(&self) -> TickStatistics {
        let state = self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let samples = state.history.len();

        if samples == 0 {
            return TickStatistics::default();
        }

        TickStatistics {
            last_ns: *state.history.back().unwrap(),
            average_ns: (state.total_time_ns / samples as u128)
                .min(u64::MAX as u128) as u64,
            min_ns: state.min_ns,
            max_ns: state.max_ns,
            samples,
        }
    }
}

impl Default for Diagnostics {
    fn default() -> Self {
        Self::new()
    }
}
