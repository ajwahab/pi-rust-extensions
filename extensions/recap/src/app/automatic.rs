//! Wait for a quiet session without holding the agent's turn open.

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use pi_ext_sdk::CancellationToken;
use pi_ext_sdk::prelude::*;

use super::{App, Config, Episode, STATUS, is_tui, mode};

const RPC_WRITE_LIMIT: Duration = Duration::from_secs(90);

impl App {
    pub async fn on_settled(self: &Arc<Self>, host: &Host, aborted: bool) -> Result<()> {
        self.cancel_pending();
        if aborted || !matches!(mode(host).as_str(), "tui" | "rpc") {
            return Ok(());
        }
        let config = self.config(host);
        if !config.auto {
            return Ok(());
        }
        // Immediate RPC recaps must reach the client before the turn ends.
        if config.idle_minutes == 0 && !is_tui(host) {
            return self.write_if_due(host, &config).await;
        }

        let token = CancellationToken::new();
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Some(token.clone());
        let (app, host) = (self.clone(), host.clone());
        let delay = Duration::from_secs(config.idle_minutes.saturating_mul(60));
        let timer = tokio::time::sleep(delay);
        tokio::spawn(async move {
            tokio::select! {
                biased;
                () = token.cancelled() => return,
                () = timer => {}
            }
            let config = app.config(&host);
            tokio::select! {
                biased;
                () = token.cancelled() => {
                    if is_tui(&host) && let Err(err) = host.set_status(STATUS, None).await {
                        pi_ext_sdk::warn!("recap: {}", err.message());
                    }
                }
                result = app.write_if_due(&host, &config) => {
                    if let Err(err) = result {
                        pi_ext_sdk::warn!("recap: {}", err.message());
                    }
                }
            }
        });
        Ok(())
    }

    // Read the branch only after the delay. A burst of follow-ups needs just one transcript.
    async fn write_if_due(&self, host: &Host, config: &Config) -> Result<()> {
        if !config.auto {
            return Ok(());
        }
        let branch = host.branch(None).await?;
        let Some(episode) = Episode::from_branch(&branch) else {
            return Ok(());
        };
        let Some(trigger) = episode.trigger(config) else {
            return Ok(());
        };
        pi_ext_sdk::debug!("recap: writing a recap ({trigger:?})");
        let write = self.write_and_show(host, episode, config, config.writer);
        if is_tui(host) {
            return write.await;
        }
        match tokio::time::timeout(RPC_WRITE_LIMIT, write).await {
            Ok(result) => result,
            Err(_) => {
                pi_ext_sdk::warn!("recap: no recap after {}s", RPC_WRITE_LIMIT.as_secs());
                Ok(())
            }
        }
    }
}
