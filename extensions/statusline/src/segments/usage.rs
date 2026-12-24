//! The `usage` and `usageReset` segments: subscription limits of the current model's provider
//! from `usage.get`. A process-wide cache holds them; the watcher refreshes it in the background.

mod format;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use pi_ext_sdk::{Host, ProviderUsage, code};

pub use format::{format_duration, format_percent, format_usage, parse_utc_ms, role, short_label};

use crate::footer::Footer;
use crate::themes::Role;

const PROVIDERS: &[&str] = &[
    "anthropic",
    "openai-codex",
    "cursor",
    "xai",
    "google-antigravity",
];
const TICK: Duration = Duration::from_secs(2);
const REFRESH: Duration = Duration::from_secs(90);
const AFTER_RUN: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Cache {
    usage: HashMap<String, ProviderUsage>,
    attempts: HashMap<&'static str, Instant>,
    run_ended: Option<&'static str>,
}

fn cache() -> MutexGuard<'static, Cache> {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The `usage.get` provider of a model provider; `None` for providers without usage data.
pub fn usage_provider(model_provider: &str) -> Option<&'static str> {
    PROVIDERS
        .iter()
        .copied()
        .find(|name| *name == model_provider)
}

pub fn lookup(model_provider: &str) -> Option<ProviderUsage> {
    cache().usage.get(usage_provider(model_provider)?).cloned()
}

pub fn store(usage: ProviderUsage) {
    cache().usage.insert(usage.provider.clone(), usage);
}

/// Text of the `usage` segment, or of `usageReset` when `details` is set.
pub fn segment_text(model_provider: &str, details: bool) -> Option<String> {
    format_usage(&lookup(model_provider)?, details, now_ms())
}

pub fn segment_role(model_provider: Option<&str>) -> Role {
    model_provider
        .and_then(lookup)
        .map_or(Role::ContextOk, |usage| role(&usage))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as i64)
}

pub(crate) fn run_ended(provider: Option<&'static str>) {
    cache().run_ended = provider;
}

pub(crate) async fn watch(host: Host, footer: Arc<Footer>) {
    loop {
        tokio::time::sleep(TICK).await;
        if !crate::footer::is_tui(&host) {
            continue;
        }
        let Some(provider) = footer.usage_provider() else {
            continue;
        };
        let Some(refresh) = cache().due(provider, Instant::now()) else {
            continue;
        };
        if !fetch(&host, provider, refresh).await {
            return;
        }
        footer.render(&host).await;
    }
}

impl Cache {
    /// If a refresh is due, should pi bypass its own cache?
    fn due(&mut self, provider: &'static str, now: Instant) -> Option<bool> {
        let after_run = self.run_ended == Some(provider);
        if let Some(previous) = self.attempts.get(provider) {
            let interval = if after_run { AFTER_RUN } else { REFRESH };
            if now.duration_since(*previous) < interval {
                return None;
            }
        }
        if after_run {
            self.run_ended = None;
        }
        self.attempts.insert(provider, now);
        Some(after_run)
    }
}

/// Fetches `provider` into the cache. `false` when pi has no `usage.get`; other errors keep
/// the cached data.
pub async fn fetch(host: &Host, provider: &str, refresh: bool) -> bool {
    match host.usage_with(Some(provider), refresh).await {
        Ok(list) => {
            if let Some(usage) = list.into_iter().find(|usage| usage.provider == provider) {
                store(usage);
            }
            true
        }
        Err(error) => error.code() != code::METHOD_NOT_FOUND,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_runs_refresh_only_their_provider_after_the_cooldown() {
        let mut cache = Cache::default();
        let now = Instant::now();
        assert_eq!(cache.due("cursor", now), Some(false));
        cache.run_ended = Some("cursor");
        assert_eq!(cache.due("xai", now), Some(false));
        assert_eq!(cache.due("cursor", now), None);
        assert_eq!(cache.due("cursor", now + AFTER_RUN), Some(true));
        assert_eq!(cache.due("cursor", now + AFTER_RUN + AFTER_RUN), None);
    }

    #[test]
    fn only_known_providers_have_usage() {
        assert_eq!(usage_provider("openai-codex"), Some("openai-codex"));
        assert_eq!(usage_provider("xai"), Some("xai"));
        assert_eq!(usage_provider("openrouter"), None);
        assert_eq!(lookup("openrouter"), None);
        assert_eq!(segment_text("openrouter", false), None);
        assert_eq!(segment_role(Some("openrouter")), Role::ContextOk);
    }

    #[test]
    fn cached_errors_hide_the_segment() {
        store(ProviderUsage {
            provider: "cursor".into(),
            error: Some("not logged in".into()),
            ..ProviderUsage::default()
        });
        assert_eq!(segment_text("cursor", false), None);
        assert_eq!(segment_text("cursor", true), None);
    }
}
