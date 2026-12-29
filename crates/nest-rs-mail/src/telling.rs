//! [`MailTelling`] — what tells the app's bus what became of its mails.

use std::any::TypeId;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use nest_rs_core::__private::{LifecycleHook, millis};
use nest_rs_core::{
    AmbientValue, Container, Continuation, LifecyclePhase, TaskContext, ambient, with_ambient,
};
use nest_rs_events::EventBus;
use tokio_util::task::TaskTracker;

use crate::mailer::tellings;
use crate::{
    MailDelivery, MailError, MailFailedEvent, MailModule, MailReceipt, MailSentEvent, TARGET,
};

/// How long a shutdown waits for the listeners of a mail's end: most of the hooks'
/// budget, what is left being the closes'.
const HEARD_OUT: Duration = Duration::from_secs(3);

/// Tells the listeners of a mailer's mails, on tasks of their own a shutdown waits for.
#[derive(Default)]
pub(crate) struct MailTelling {
    /// The app's bus, where it has one, set once by the boot's wiring.
    bus: OnceLock<Arc<EventBus>>,
    tasks: TaskTracker,
}

impl MailTelling {
    pub(crate) fn on(&self, bus: Arc<EventBus>) {
        self.bus.get_or_init(|| bus);
    }

    /// Tell what became of `delivery`, if anybody is told, and wait for nobody: a job
    /// sending a mail would else be cut by a slow listener, and send it again.
    pub(crate) fn tell(&self, delivery: &MailDelivery, sent: &Result<MailReceipt, MailError>) {
        let Some(bus) = self.bus.get().cloned() else {
            return;
        };
        if delivery.as_written().is_untold() {
            return;
        }
        let mail = delivery.message().name().to_owned();
        let message_id = delivery.message_id().clone();
        let ended = match sent {
            Ok(receipt) => Ok(receipt.backend_id().map(str::to_owned)),
            Err(failed) => Err(failed.is_permanent()),
        };
        let telling = with_ambient(Arc::new(Told), async move {
            match ended {
                Ok(backend_id) => {
                    let event = MailSentEvent {
                        mail,
                        message_id,
                        backend_id,
                    };
                    bus.emit(event).await;
                }
                Err(permanent) => {
                    let event = MailFailedEvent {
                        mail,
                        message_id,
                        permanent,
                    };
                    bus.emit(event).await;
                }
            }
        });
        // Under the sender's scope and on the pool: its transaction, rolled back, would
        // drop an event telling of a mail that left.
        let carried = TaskContext::capture(Continuation::Commit);
        self.tasks.spawn(carried.carry(telling));
    }

    async fn heard_out(&self) {
        self.tasks.close();
        self.tasks.wait().await;
        self.tasks.reopen();
    }
}

/// What the listeners of a mail's end run under: a mail stored or sent there tells no
/// event of its own, as SMTP reports no failure of a report (RFC 5321 section 6.1).
struct Told;

impl AmbientValue for Told {}

/// Whether a listener of a mail's end is what runs here.
pub(crate) fn is_running() -> bool {
    ambient::<Told>().is_some()
}

// Once the edges stopped, and before any resource a listener writes to closes.
nest_rs_core::inventory::submit! {
    LifecycleHook {
        phase: LifecyclePhase::OnModuleDestroy,
        host: "MailModule",
        method: "hear_listeners_out",
        declaration_index: 0,
        origin: module_path!(),
        host_type_id: TypeId::of::<MailModule>,
        present: |container| tellings(container).iter().any(|it| it.bus.get().is_some()),
        run: |container| Box::pin(hear_listeners_out(container)),
    }
}

async fn hear_listeners_out(container: &Container) -> anyhow::Result<()> {
    let hearing = async {
        for telling in tellings(container) {
            telling.heard_out().await;
        }
    };
    if tokio::time::timeout(HEARD_OUT, hearing).await.is_err() {
        tracing::warn!(
            target: TARGET,
            waited_ms = millis(HEARD_OUT),
            "a listener of a mail's end was still running as the app stopped",
        );
    }
    Ok(())
}
