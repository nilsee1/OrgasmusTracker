//! Sending Bot API requests in spite of Telegram's flood control.
//!
//! Telegram answers too many requests with "429 Too Many Requests" and the
//! number of seconds to wait. Such a request was not executed, so it is safe
//! to send the same request again after that time.

use std::future::Future;
use std::time::Duration;

use teloxide::requests::{Output, Request};
use teloxide::RequestError;

/// How often a request refused by the flood control is sent again.
pub const MAX_RETRIES: u32 = 3;

/// Longest total waiting time for one request. Updates of one chat are handled
/// one after the other, so a longer wait would only pile up updates.
pub const MAX_TOTAL_WAIT: Duration = Duration::from_secs(30);

/// Retrying for every Bot API request: `bot.send_message(…).with_retry().await`.
pub trait RetryExt: Request<Err = RequestError> + Sized {
    /// Send the request. If Telegram's flood control refuses it, wait as long
    /// as Telegram asks for and send it again, at most `MAX_RETRIES` times and
    /// `MAX_TOTAL_WAIT` in total. Every other error is returned immediately:
    /// after e.g. a network error the request may have been executed already.
    ///
    /// Not used for replies to users without access, so that strangers cannot
    /// keep the bot waiting.
    fn with_retry(self) -> impl Future<Output = Result<Output<Self>, RequestError>> + Send;
}

impl<R> RetryExt for R
where
    R: Request<Err = RequestError> + Send + Sync,
    Output<R>: Send,
{
    async fn with_retry(self) -> Result<Output<R>, RequestError> {
        let mut waited = Duration::ZERO;
        for attempt in 1..=MAX_RETRIES {
            let result = self.send_ref().await;
            let wait = match &result {
                Err(RequestError::RetryAfter(seconds)) => seconds.duration(),
                _ => return result,
            };
            waited += wait;
            if waited > MAX_TOTAL_WAIT {
                return result;
            }
            log::warn!(
                "Telegram-Limit erreicht, Versuch {}/{} in {} s.",
                attempt,
                MAX_RETRIES,
                wait.as_secs()
            );
            tokio::time::sleep(wait).await;
        }
        self.send().await
    }
}
