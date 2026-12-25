use crate::systems::dependencies::JobHandle;

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum JobPriority {
    High = 0,
    Normal = 1,
    Low = 2,
}

impl JobPriority {
    fn index(self) -> usize {
        self as usize
    }
}

struct QueueState {
    queues: [VecDeque<Job>; 3],
    active_jobs: usize,
    shutting_down: bool,
}

impl QueueState {
    fn new() -> Self {
        Self {
            queues: std::array::from_fn(|_| VecDeque::new()),
            active_jobs: 0,
            shutting_down: false,
        }
    }

    fn is_empty(&self) -> bool {
        self.queues.iter().all(|queue| queue.is_empty())
    }

    fn pop_next(&mut self) -> Option<Job> {
        // High -> Normal -> Low
        for queue in &mut self.queues {
            if let Some(job) = queue.pop_front() {
                return Some(job);
            }
        }

        None
    }
}

struct Shared {
    state: Mutex<QueueState>,
    work_available: Condvar,
    idle: Condvar,
}

struct JobGroupState {
    pending_jobs: AtomicUsize,
    mutex: Mutex<()>,
    completed: Condvar,
}

#[derive(Clone)]
pub struct JobGroup {
    state: Arc<JobGroupState>,
}

impl JobGroup {
    pub fn new() -> Self {
        Self {
            state: Arc::new(JobGroupState {
                pending_jobs: AtomicUsize::new(0),
                mutex: Mutex::new(()),
                completed: Condvar::new(),
            }),
        }
    }

    fn add_job(&self) {
        let _guard = self.state.mutex
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        self.state.pending_jobs.fetch_add(1, Ordering::AcqRel);
    }

    fn finish_job(&self) {
        let _guard = self.state.mutex
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        let previous = self.state.pending_jobs.fetch_sub(1, Ordering::AcqRel);

        if previous == 1 {
            self.state.completed.notify_all();
        }
    }

    pub fn pending_jobs(&self) -> usize {
        self.state.pending_jobs.load(Ordering::Acquire)
    }

    pub fn wait(&self) {
        let mut guard = self.state.mutex
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        while self.pending_jobs() != 0 {
            guard = self.state.completed
                .wait(guard)
                .unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Default for JobGroup {
    fn default() -> Self {
        Self::new()
    }
}

struct JobGroupCompletion {
    group: JobGroup,
}

impl Drop for JobGroupCompletion {
    fn drop(&mut self) {
        self.group.finish_job();
    }
}

struct JobCompletion {
    handle: JobHandle,
}

impl Drop for JobCompletion {
    fn drop(&mut self) {
        self.handle.mark_completed();
    }
}

pub struct JobSystem {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl JobSystem {
    pub fn submit_with_handle<F>(
        &self,
        priority: JobPriority,
        job: F,
    ) -> Option<JobHandle>
    where
        F: FnOnce() + Send + 'static,
    {
        let handle = JobHandle::new();
        let completion = JobCompletion {
            handle: handle.clone(),
        };

        let wrapped_job = move || {
            let _completion = completion;
            job();
        };

        if !self.submit_with_priority(priority, wrapped_job) {
            return None;
        }

        Some(handle)
    }

    pub fn submit_after<F>(
        &self,
        dependency: &JobHandle,
        priority: JobPriority,
        job: F,
    ) -> Option<JobHandle>
    where
        F: FnOnce() + Send + 'static,
    {
        self.submit_after_all(
            std::slice::from_ref(dependency),
            priority,
            job,
        )
    }

    pub fn submit_after_all<F>(
        &self,
        dependencies: &[JobHandle],
        priority: JobPriority,
        job: F,
    ) -> Option<JobHandle>
    where
        F: FnOnce() + Send + 'static,
    {
        let handle = JobHandle::new();

        let completion = JobCompletion {
            handle: handle.clone(),
        };

        // Impede a execução antes de registrar todas as dependências.
        let remaining = Arc::new(AtomicUsize::new(
            dependencies.len() + 1
        ));

        let shared = Arc::clone(&self.shared);
        let remaining_for_job = Arc::clone(&remaining);

        let job = Arc::new(Mutex::new(Some(Box::new(move || {
            let _completion = completion;
            job();
        }) as Job)));

        for dependency in dependencies {
            let remaining = Arc::clone(&remaining_for_job);
            let remaining_for_registration = Arc::clone(&remaining);

            let shared = Arc::clone(&shared);
            let job = Arc::clone(&job);

            let callback = Box::new(move || {
                if remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                    let job = job.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .take();

                    if let Some(job) = job {
                        let mut state = shared.state.lock()
                            .unwrap_or_else(|e| e.into_inner());

                        if !state.shutting_down {
                            state.queues[priority.index()].push_back(job);
                            shared.work_available.notify_one();
                        }
                    }
                }
            });

            if !dependency.on_complete(callback) {
                // A dependência já estava concluída.
                remaining_for_registration.fetch_sub(1, Ordering::AcqRel);
            }
        }

        // Libera a barreira de registro.
        if remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
            let job = job.lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();

            if let Some(job) = job {
                let mut state = self.shared.state.lock()
                    .unwrap_or_else(|e| e.into_inner());

                if !state.shutting_down {
                    state.queues[priority.index()].push_back(job);
                    self.shared.work_available.notify_one();
                }
            }
        }

        Some(handle)
    }
    
    pub fn submit_to_group<F>(
        &self,
        group: &JobGroup,
        job: F,
    ) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        self.submit_to_group_with_priority(
            group,
            JobPriority::Normal,
            job,
        )
    }

    pub fn submit_to_group_with_priority<F>(
        &self,
        group: &JobGroup,
        priority: JobPriority,
        job: F,
    ) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        let mut state = self.shared.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        if state.shutting_down {
            return false;
        }

        group.add_job();

        let completion = JobGroupCompletion {
            group: group.clone(),
        };

        let wrapped_job = Box::new(move || {
            let _completion = completion;
            job();
        });

        state.queues[priority.index()].push_back(wrapped_job);

        self.shared.work_available.notify_one();

        true
    }
    
    pub fn new(worker_count: usize) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::new(QueueState::new()),
            work_available: Condvar::new(),
            idle: Condvar::new(),
        });

        let mut workers = Vec::new();

        for _ in 0..worker_count.max(1) {
            let worker_shared = Arc::clone(&shared);

            let worker = thread::spawn(move || loop {
                let job = {
                    let mut state = worker_shared.state
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());

                    while state.is_empty() && !state.shutting_down {
                        state = worker_shared.work_available
                            .wait(state)
                            .unwrap_or_else(|e| e.into_inner());
                    }

                    if state.shutting_down && state.is_empty() {
                        return;
                    }

                    let job = state.pop_next().unwrap();
                    state.active_jobs += 1;
                    job
                };

                let _ = catch_unwind(AssertUnwindSafe(job));

                let mut state = worker_shared.state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());

                state.active_jobs -= 1;

                if state.is_empty() && state.active_jobs == 0 {
                    worker_shared.idle.notify_all();
                }
            });

            workers.push(worker);
        }

        Self { shared, workers }
    }

    // Compatibilidade: jobs antigos continuam com prioridade Normal.
    pub fn submit<F>(&self, job: F) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        self.submit_with_priority(JobPriority::Normal, job)
    }

    pub fn submit_with_priority<F>(
        &self,
        priority: JobPriority,
        job: F,
    ) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        let mut state = self.shared.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        if state.shutting_down {
            return false;
        }

        state.queues[priority.index()].push_back(Box::new(job));

        self.shared.work_available.notify_one();
        true
    }

    pub fn wait_idle(&self) {
        let mut state = self.shared.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        while !state.is_empty() || state.active_jobs != 0 {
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

#[test]
fn test_job_priority_order() {
    use std::sync::{Arc, Mutex};

    let system = JobSystem::new(1);
    let results = Arc::new(Mutex::new(Vec::new()));

    let blocker = Arc::clone(&results);

    // Ocupa o único worker até os outros jobs serem enviados.
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();

    system.submit(move || {
        started_tx.send(()).unwrap();
        release_rx.recv().unwrap();
    });

    started_rx.recv().unwrap();

    for (priority, value) in [
        (JobPriority::Low, 3),
        (JobPriority::High, 1),
        (JobPriority::Normal, 2),
    ] {
        let results = Arc::clone(&results);

        assert!(system.submit_with_priority(priority, move || {
            results.lock().unwrap().push(value);
        }));
    }

    release_tx.send(()).unwrap();
    system.wait_idle();

    assert_eq!(*blocker.lock().unwrap(), vec![1, 2, 3]);
}