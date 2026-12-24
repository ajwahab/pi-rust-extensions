use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;
use tokio::sync::Notify;

/// Session operations the pipeline needs; `Host` implements it, tests use a fake.
pub trait MemoryHost: Send + Sync {
    fn branch(&self) -> impl Future<Output = Result<Vec<Value>, String>> + Send;
    fn append(
        &self,
        custom_type: &str,
        data: Value,
    ) -> impl Future<Output = Result<(), String>> + Send;
    fn notify(&self, message: String, level: &str) -> impl Future<Output = ()> + Send;
    fn context_tokens(&self) -> impl Future<Output = Option<u64>> + Send;
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmptyBackoff {
    pub session_identity: Option<String>,
    pub coverage_id: Option<String>,
    pub tokens_at_empty: u64,
}

#[derive(Debug, Clone, Default)]
pub struct RunState {
    pub phase: Option<&'static str>,
    pub last_observer_error: Option<String>,
    pub last_reflector_error: Option<String>,
    pub last_dropper_error: Option<String>,
    pub observer_empty_backoff: Option<EmptyBackoff>,
    pub reflector_backoff: Option<EmptyBackoff>,
}

/// Process-wide flags and run state, shared by handlers and background tasks.
#[derive(Default)]
pub struct Runtime {
    pub consolidation_in_flight: AtomicBool,
    pub compact_in_flight: AtomicBool,
    pub compact_hook_in_flight: AtomicBool,
    pub project_untrusted_notified: AtomicBool,
    pub state: Mutex<RunState>,
    finished: Notify,
    growth: Mutex<Growth>,
}

/// What `turn_end` knows between full checks, which read the whole branch from pi.
#[derive(Default)]
struct Growth {
    /// Tokens left before a stage was due at the last check; zero forces the next check.
    headroom: u64,
    /// Estimated tokens the turns since that check added.
    since_check: u64,
}

impl Runtime {
    pub fn state(&self) -> std::sync::MutexGuard<'_, RunState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sets `flag` when it was clear; the returned guard clears it on drop.
    pub fn claim<'a>(&'a self, flag: &'a AtomicBool) -> Option<FlagGuard<'a>> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| FlagGuard {
                flag,
                finished: &self.finished,
            })
    }

    /// Compaction from `agent_settled` or the `session_before_compact` hook is running.
    pub fn compacting(&self) -> bool {
        self.compact_in_flight.load(Ordering::SeqCst)
            || self.compact_hook_in_flight.load(Ordering::SeqCst)
    }

    pub fn consolidating(&self) -> bool {
        self.consolidation_in_flight.load(Ordering::SeqCst)
    }

    pub async fn wait_for_consolidation(&self) {
        loop {
            let finished = self.finished.notified();
            if !self.consolidating() {
                return;
            }
            finished.await;
        }
    }

    /// Adds one turn's estimate and says whether the turns since the last check could have
    /// used up half its headroom. The half allows for estimates that are off by up to 2x.
    pub fn turn_may_be_due(&self, estimate: u64) -> bool {
        let mut growth = self.growth.lock().unwrap_or_else(|p| p.into_inner());
        growth.since_check = growth.since_check.saturating_add(estimate);
        growth.since_check.saturating_mul(2) >= growth.headroom
    }

    /// Records a full check: `headroom` tokens until a stage is due, or zero when unknown.
    pub fn checked(&self, headroom: u64) {
        let mut growth = self.growth.lock().unwrap_or_else(|p| p.into_inner());
        *growth = Growth {
            headroom,
            since_check: 0,
        };
    }

    pub fn begin_consolidation(&self) {
        let mut state = self.state();
        state.phase = None;
        state.last_observer_error = None;
        state.last_reflector_error = None;
        state.last_dropper_error = None;
    }

    pub fn set_phase(&self, phase: Option<&'static str>) {
        self.state().phase = phase;
    }

    pub fn record_stage_error(&self, phase: &str, message: &str) {
        let mut state = self.state();
        let slot = match phase {
            "observer" => &mut state.last_observer_error,
            "reflector" => &mut state.last_reflector_error,
            _ => &mut state.last_dropper_error,
        };
        *slot = Some(message.to_owned());
    }
}

pub struct FlagGuard<'a> {
    flag: &'a AtomicBool,
    finished: &'a Notify,
}

impl Drop for FlagGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::SeqCst);
        self.finished.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::Runtime;

    #[test]
    fn turns_check_first_then_once_half_the_headroom_may_be_used() {
        let runtime = Runtime::default();
        assert!(runtime.turn_may_be_due(1), "no check yet");
        runtime.checked(10_000);
        assert!(!runtime.turn_may_be_due(2_000));
        assert!(!runtime.turn_may_be_due(2_999));
        assert!(
            runtime.turn_may_be_due(1),
            "5,000 estimated tokens can be 10,000 real ones"
        );
        runtime.checked(10_000);
        assert!(
            !runtime.turn_may_be_due(4_999),
            "a check starts the count again"
        );
    }

    #[test]
    fn a_due_or_failed_check_makes_the_next_turn_check() {
        let runtime = Runtime::default();
        runtime.checked(0);
        assert!(runtime.turn_may_be_due(0));
    }
}
