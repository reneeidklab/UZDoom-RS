
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

type Job = Box<dyn FnOnce() + Send + 'static>;

struct QueueState {
    jobs: VecDeque<Job>,
    active_jobs: usize,
    shutting_down: bool,
}

struct Shared {
    state: Mutex<QueueState>,
    work_available: Condvar,
    idle: Condvar,
}

pub struct JobSystem {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl JobSystem {
    pub fn new(worker_count: usize) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(QueueState {
                jobs: VecDeque::new(),
                active_jobs: 0,
                shutting_down: false,
            }),
            work_available: Condvar::new(),
            idle: Condvar::new(),
        });

        let mut workers = Vec::new();

        for _ in 0..worker_count.max(1) {
            let worker_shared = Arc::clone(&shared);

            let worker = thread::spawn(move || {
                loop {
                    let job = {
                        let mut state = worker_shared
                            .state
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());

                        while state.jobs.is_empty()
                            && !state.shutting_down
                        {
                            state = worker_shared
                                .work_available
                                .wait(state)
                                .unwrap_or_else(|e| e.into_inner());
                        }

                        if state.shutting_down && state.jobs.is_empty() {
                            return;
                        }

                        let job = state.jobs.pop_front().unwrap();
                        state.active_jobs += 1;

                        job
                    };

                    // Isola panics para não perder o worker.
                    let _ = catch_unwind(AssertUnwindSafe(job));

                    let mut state = worker_shared
                        .state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());

                    state.active_jobs -= 1;

                    if state.jobs.is_empty() && state.active_jobs == 0 {
                        worker_shared.idle.notify_all();
                    }
                }
            });

            workers.push(worker);
        }

        Self {
            shared,
            workers,
        }
    }

    pub fn submit<F>(&self, job: F) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        let mut state = self.shared.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        if state.shutting_down {
            return false;
        }

        state.jobs.push_back(Box::new(job));

        self.shared.work_available.notify_one();

        true
    }

    pub fn wait_idle(&self) {
        let mut state = self.shared.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        while !state.jobs.is_empty() || state.active_jobs != 0 {
            state = self.shared.idle
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn worker_count(&self) -> usize {
        self.workers.len()
    }
}

impl Drop for JobSystem {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state
                .lock()
                .unwrap_or_else(|e| e.into_inner());

            state.shutting_down = true;
        }

        self.shared.work_available.notify_all();

        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn test_job_execution() {
        let system = JobSystem::new(4);
        let counter = Arc::new(AtomicUsize::new(0));

        for _ in 0..1000 {
            let counter = Arc::clone(&counter);

            assert!(system.submit(move || {
                counter.fetch_add(1, Ordering::Relaxed);
            }));
        }

        system.wait_idle();

        assert_eq!(counter.load(Ordering::Relaxed), 1000);
    }

    #[test]
    fn test_worker_count() {
        let system = JobSystem::new(4);

        assert_eq!(system.worker_count(), 4);
    }
}