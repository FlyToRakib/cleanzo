//! Background jobs: one of each kind at a time, throttled progress, cooperative cancel.

use crate::{Sink, new_id};
use cleanzo_domain::*;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(150);
const KEEP_FINISHED: usize = 32;

struct Entry {
    token: Arc<JobToken>,
    last: JobProgress,
}

struct Shared {
    jobs: Mutex<HashMap<String, Entry>>,
    sink: Sink,
    /// Held during every disk change, so two never overlap.
    mutation: Mutex<()>,
}

pub struct Jobs(Arc<Shared>);

impl Shared {
    fn publish(&self, p: JobProgress) {
        if let Some(e) = self.jobs.lock().get_mut(&p.job_id) {
            e.last = p.clone();
        }
        (self.sink)(p);
    }
}

impl Jobs {
    pub fn new(sink: Sink) -> Self {
        Self(Arc::new(Shared { jobs: Mutex::default(), sink, mutation: Mutex::default() }))
    }

    /// Run a short disk change, or refuse if a cleanup is in progress.
    pub fn exclusive<T>(&self, f: impl FnOnce() -> T) -> Result<T> {
        let _guard = self.0.mutation.try_lock().ok_or_else(|| AppError::Refused("Wait for the current cleanup to finish.".into()))?;
        Ok(f())
    }

    pub fn start(&self, kind: &str, work: impl FnOnce(&JobToken, &str) -> Result<Option<String>> + Send + 'static) -> Result<String> {
        let id = new_id();
        let token = Arc::new(JobToken::default());
        let first = JobProgress {
            job_id: id.clone(),
            kind: kind.into(),
            state: JobState::Running,
            sequence: 0,
            phase: "Starting".into(),
            items: 0,
            bytes: 0,
            total: None,
            elapsed_ms: 0,
            result_id: None,
            error: None,
        };
        {
            let mut jobs = self.0.jobs.lock();
            if jobs.values().any(|j| j.last.state == JobState::Running && j.last.kind == kind) {
                return Err(AppError::Refused("This is already running.".into()));
            }
            if jobs.len() > KEEP_FINISHED {
                jobs.retain(|_, j| j.last.state == JobState::Running);
            }
            jobs.insert(id.clone(), Entry { token: token.clone(), last: first.clone() });
        }
        let shared = self.0.clone();
        let (job_id, mutates) = (id.clone(), kind == "cleanup");
        std::thread::Builder::new()
            .name(kind.into())
            .spawn(move || {
                let started = Instant::now();
                let snapshot = |sequence, state| {
                    let (phase, items, bytes, total) = token.read();
                    JobProgress {
                        sequence,
                        state,
                        phase,
                        items,
                        bytes,
                        total,
                        elapsed_ms: started.elapsed().as_millis() as u64,
                        ..first.clone()
                    }
                };
                let (stop, stopped) = channel::<()>();
                let result = std::thread::scope(|s| {
                    let (shared, snapshot) = (&shared, &snapshot);
                    let ticker = s.spawn(move || {
                        let mut n = 1;
                        while stopped.recv_timeout(TICK) == Err(RecvTimeoutError::Timeout) {
                            shared.publish(snapshot(n, JobState::Running));
                            n += 1;
                        }
                        n
                    });
                    let _guard = mutates.then(|| shared.mutation.lock());
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&token, &job_id)))
                        .unwrap_or_else(|_| Err(AppError::Internal("Something went wrong inside Cleanzo.".into())));
                    drop(stop);
                    (r, ticker.join().unwrap_or(u64::MAX))
                });
                let (outcome, n) = result;
                let mut last = snapshot(n, JobState::Completed);
                match outcome {
                    Ok(r) => {
                        last.result_id = r;
                        if token.cancelled() {
                            last.state = JobState::Cancelled;
                        }
                    }
                    Err(e) => {
                        tracing::warn!(kind = %last.kind, error = %e, "job failed");
                        last.state = JobState::Failed;
                        last.error = Some(e.to_string());
                    }
                }
                shared.publish(last);
            })
            .map_err(|e| AppError::Internal(e.to_string()))?;
        Ok(id)
    }

    /// Jobs still running, for a window that was reloaded.
    pub fn running(&self) -> Vec<JobProgress> {
        self.0.jobs.lock().values().filter(|j| j.last.state == JobState::Running).map(|j| j.last.clone()).collect()
    }

    /// True while anything on disk is being changed.
    pub fn changing(&self) -> bool {
        self.0.mutation.is_locked() || self.running().iter().any(|j| j.kind == "cleanup")
    }

    pub fn cancel(&self, id: &str) {
        if let Some(j) = self.0.jobs.lock().get(id) {
            j.token.cancel();
        }
    }

    pub fn status(&self, id: &str) -> Option<JobProgress> {
        self.0.jobs.lock().get(id).map(|j| j.last.clone())
    }
}
