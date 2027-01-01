//! Running the bot: receive updates until the process is asked to stop.

use std::future::Future;
use std::sync::Arc;

use futures::stream::{Map, StreamExt};
use teloxide::dispatching::dialogue::InMemStorage;
use teloxide::prelude::*;
use teloxide::stop::StopToken;
use teloxide::types::{AllowedUpdate, Update, UpdateKind};
use teloxide::update_listeners::{
    polling_default, AsUpdateStream, Polling, PollingStream, UpdateListener,
};
use teloxide::RequestError;
use tokio::signal::unix::{signal, SignalKind};

use crate::bot::{register_commands, schema, HandlerError};
use crate::config::Config;
use crate::database::Database;
use crate::handlers::State;
use crate::logging::{
    describe_handler_error, describe_raw_update, describe_request_error, describe_update,
};

/// Completes when the process is asked to stop: SIGTERM (`docker stop`,
/// `docker compose up` with a new image) or SIGINT (Ctrl+C).
///
/// Call this first thing after the start. From then on a signal is kept until
/// the returned future is awaited. Before that, a process with PID 1, as in
/// the container, ignores SIGTERM, and Docker kills it after 10 seconds.
pub fn stop_signal() -> std::io::Result<impl Future<Output = ()>> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    })
}

/// Register the command menus and handle updates until `stop` completes.
/// Updates that are being handled at that moment are finished first. Returns
/// an error if Telegram cannot be reached at the start.
pub async fn run(
    bot: Bot,
    config: Arc<Config>,
    db: Arc<Database>,
    stop: impl Future<Output = ()>,
) -> Result<(), RequestError> {
    let mut dispatcher = Dispatcher::builder(bot.clone(), schema())
        .dependencies(dptree::deps![
            InMemStorage::<State>::new(),
            Arc::clone(&config),
            db
        ])
        // The defaults of teloxide log the complete update or error
        .default_handler(|update| async move {
            log::info!("Nicht verarbeitet: {}", describe_update(&update));
        })
        .error_handler(Arc::new(|error: HandlerError| async move {
            log::error!(
                "Fehler beim Verarbeiten eines Updates: {}",
                describe_handler_error(&error)
            );
        }))
        .build();
    let shutdown_token = dispatcher.shutdown_token();

    let work = async {
        register_commands(&bot, &config).await;
        let listener = WithoutRawUpdates(polling_default(bot).await);
        let error_handler = Arc::new(|error: RequestError| async move {
            log::error!(
                "Fehler beim Abrufen neuer Nachrichten: {}",
                describe_request_error(&error)
            );
        });
        dispatcher
            .try_dispatch_with_listener(listener, error_handler)
            .await
    };
    let stop = async {
        stop.await;
        log::info!("Stoppsignal erhalten, der Bot wird beendet.");
        if shutdown_token.shutdown().is_ok() {
            // `work` ends as soon as the running updates are finished
            std::future::pending::<()>().await;
        }
        // Otherwise the bot is still starting and has not received anything
    };
    tokio::select! {
        result = work => result,
        () = stop => Ok(()),
    }
}

/// The normal update listener, but without the content of updates that teloxide
/// cannot parse (e.g. after a change of the Bot API). The dispatcher logs
/// these updates completely.
struct WithoutRawUpdates(Polling<Bot>);

type UpdateResult = Result<Update, RequestError>;

impl UpdateListener for WithoutRawUpdates {
    type Err = RequestError;

    fn stop_token(&mut self) -> StopToken {
        self.0.stop_token()
    }

    fn hint_allowed_updates(&mut self, hint: &mut dyn Iterator<Item = AllowedUpdate>) {
        self.0.hint_allowed_updates(hint);
    }
}

impl<'a> AsUpdateStream<'a> for WithoutRawUpdates {
    type StreamErr = RequestError;
    type Stream = Map<PollingStream<'a, Bot>, fn(UpdateResult) -> UpdateResult>;

    fn as_stream(&'a mut self) -> Self::Stream {
        self.0.as_stream().map(without_raw_update)
    }
}

fn without_raw_update(result: UpdateResult) -> UpdateResult {
    result.map(|mut update| {
        if let UpdateKind::Error(raw) = &mut update.kind {
            *raw = format!("{}, ID {}", describe_raw_update(raw), update.id.0).into();
        }
        update
    })
}
