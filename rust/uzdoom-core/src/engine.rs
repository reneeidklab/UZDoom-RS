
use crate::systems::diagnostics::Diagnostics;
use crate::systems::jobs::JobSystem;

pub struct UzrsEngine {
    pub tick_rate: u32,
    pub diagnostics: Diagnostics,
    pub jobs: JobSystem,
}

impl UzrsEngine {
    pub fn new(tick_rate: u32) -> Self {
        let worker_count = std::thread::available_parallelism()
            .map(|count| count.get().saturating_sub(1).max(1))
            .unwrap_or(1);

        Self {
            tick_rate: if tick_rate == 0 {
                35
            } else {
                tick_rate.clamp(1, 1000)
            },
            diagnostics: Diagnostics::new(),
            jobs: JobSystem::new(worker_count),
        }
    }

    pub fn tick(&self) {
        self.diagnostics.tick();
    }

    pub fn begin_tick(&self) {
        self.diagnostics.begin_tick();
    }

    pub fn end_tick(&self) {
        self.diagnostics.end_tick();
    }
}
