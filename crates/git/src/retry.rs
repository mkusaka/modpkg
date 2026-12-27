//! npm/git lib/spawn.js supports either a retry object or fetchRetry* flags.
//! The error classifier independently caps transient failures at three tries.
use std::time::Duration;

#[derive(Clone, Copy)]
pub struct RetryPolicy {
    pub retries: usize,
    pub factor: u32,
    pub min_timeout: Duration,
    pub max_timeout: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            retries: 2,
            factor: 10,
            min_timeout: Duration::from_secs(1),
            max_timeout: Duration::from_secs(60),
        }
    }
}

impl RetryPolicy {
    pub(crate) fn delay(self, attempt: usize) -> Duration {
        let mut delay = self.min_timeout;
        for _ in 1..attempt {
            delay = delay.saturating_mul(self.factor);
        }
        delay.min(self.max_timeout)
    }
}

#[derive(Default)]
pub struct RetryOptions {
    pub retry: Option<RetryPolicy>,
    pub fetch_retries: Option<usize>,
    pub fetch_retry_factor: Option<u32>,
    pub fetch_retry_mintimeout: Option<u64>,
    pub fetch_retry_maxtimeout: Option<u64>,
}

impl RetryOptions {
    pub(crate) fn policy(&self) -> RetryPolicy {
        self.retry.unwrap_or_else(|| {
            let default = RetryPolicy::default();
            let timeout = |value: Option<u64>, fallback| {
                value
                    .filter(|&v| v != 0)
                    .map(Duration::from_millis)
                    .unwrap_or(fallback)
            };
            RetryPolicy {
                retries: self
                    .fetch_retries
                    .filter(|&v| v != 0)
                    .unwrap_or(default.retries),
                factor: self
                    .fetch_retry_factor
                    .filter(|&v| v != 0)
                    .unwrap_or(default.factor),
                min_timeout: timeout(self.fetch_retry_mintimeout, default.min_timeout),
                max_timeout: timeout(self.fetch_retry_maxtimeout, default.max_timeout),
            }
        })
    }
}

/// The transport never includes command arguments or URLs in a retry event.
#[derive(Clone, Copy)]
pub struct RetryEvent {
    pub attempt: usize,
}

impl RetryEvent {
    /// Supply a public label, such as "ls-remote", for the diagnostic.
    pub fn log_entry(self, label: &str) -> (&'static str, &'static str, String) {
        let message = format!("Retrying git command: {label} attempt # {}", self.attempt);
        ("silly", "git", message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_policy_wins_and_caps_delay() {
        let policy = RetryOptions {
            retry: Some(RetryPolicy {
                retries: 0,
                factor: 8,
                min_timeout: Duration::from_millis(10),
                max_timeout: Duration::from_millis(25),
            }),
            fetch_retries: Some(1),
            fetch_retry_factor: Some(2),
            ..Default::default()
        }
        .policy();
        assert_eq!(policy.retries, 0);
        assert_eq!(policy.delay(1), Duration::from_millis(10));
        assert_eq!(policy.delay(2), Duration::from_millis(25));
    }
}
