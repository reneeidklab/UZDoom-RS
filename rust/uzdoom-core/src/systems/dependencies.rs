
use std::sync::{
    Arc,
    Condvar,
    Mutex,
};

pub(crate) type CompletionCallback = Box<dyn FnOnce() + Send + 'static>;

struct JobHandleState {
    completed: bool,
    callbacks: Vec<CompletionCallback>,
}

pub struct JobHandle {
    state: Arc<JobHandleInner>,
}

struct JobHandleInner {
    state: Mutex<JobHandleState>,
    completion: Condvar,
}

impl JobHandle {
    pub fn new() -> Self {
        Self {
            state: Arc::new(JobHandleInner {
                state: Mutex::new(JobHandleState {
                    completed: false,
                    callbacks: Vec::new(),
                }),
                completion: Condvar::new(),
            }),
        }
    }

    pub fn is_completed(&self) -> bool {
        self.state.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .completed
    }

    pub fn wait(&self) {
        let mut state = self.state.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        while !state.completed {
            state = self.state.completion
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
    }

    pub(crate) fn mark_completed(&self) {
        let callbacks = {
            let mut state = self.state.state
                .lock()
                .unwrap_or_else(|e| e.into_inner());

            if state.completed {
                return;
            }

            state.completed = true;

            self.state.completion.notify_all();

            std::mem::take(&mut state.callbacks)
        };

        // Nunca executar callbacks segurando o mutex.
        for callback in callbacks {
            callback();
        }
    }

    // Retorna true se o callback foi registrado.
    // Retorna false se o job já estava concluído.
    pub(crate) fn on_complete(
        &self,
        callback: CompletionCallback,
    ) -> bool {
        let mut state = self.state.state
            .lock()
            .unwrap_or_else(|e| e.into_inner());

        if state.completed {
            return false;
        }

        state.callbacks.push(callback);
        true
    }
}

impl Clone for JobHandle {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
        }
    }
}

impl Default for JobHandle {
    fn default() -> Self {
        Self::new()
    }
}
