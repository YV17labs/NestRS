//! [`MailCarrier`] — one mailer's server, as every mailer that may ask it does.

use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use nest_rs_core::__private::shorten;
use nest_rs_core::{
    AmbientValue, Backoff, Continuation, Instance, Retries, Unanswered, ambient, error_message,
    process_seed, with_ambient, within,
};
use tokio::time::Instant;

use crate::instance::MailInstance;
use crate::transport::OwnTransport;
use crate::transports::{FileTransport, MemoryTransport, SmtpTransport};
use crate::{MailDelivery, MailError, MailReceipt, MailTransport, TARGET};

/// How long a server that could not be used is asked last.
const REST: Backoff = Backoff::new(Duration::from_secs(5), Duration::from_mins(1));

/// The server of the mailer `instance` names, shared by that mailer and by each one
/// it stands in for, so that all of them know when it cannot be used.
pub(crate) struct MailCarrier {
    instance: MailInstance,
    /// What a mail leaves by, set once: a listed one is built after its mailer.
    transport: OnceLock<BoundTransport>,
    /// Whether a test's double stands in for the transport, its capture included.
    doubled: bool,
    /// The mailer it hands over to, by its label.
    fallback: Option<String>,
    rest: Mutex<Rest>,
}

struct BoundTransport {
    transport: Arc<dyn MailTransport>,
    /// Whether it is one of those a URL names.
    named_by_a_url: bool,
}

/// What transports of the app's own are handing over here, each its carrier's address and
/// the mail's name: one may send that mail by a mailer whose `FALLBACK` leads back to it,
/// and any other mail is one of its own.
struct HandingOver(Vec<(usize, String)>);

impl HandingOver {
    /// `mail` added, handed to `carrier`, or its refusal where it is there already.
    fn entering(carrier: &MailCarrier, mail: &str) -> Result<Arc<Self>, MailError> {
        let mut entered = ambient::<Self>().map_or_else(Vec::new, |it| it.0.clone());
        let own = (std::ptr::from_ref(carrier).addr(), mail.to_owned());
        if entered.contains(&own) {
            return Err(MailError::unavailable(
                "its transport is handing this mail over by a mailer that leads back to it",
            ));
        }
        entered.push(own);
        Ok(Arc::new(Self(entered)))
    }
}

impl AmbientValue for HandingOver {
    fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
        // What the transport may wait on: a commit's listeners are told once it ended.
        matches!(into, Continuation::Batch | Continuation::Task).then_some(self)
    }
}

struct Rest {
    waits: Retries,
    until: Option<Instant>,
}

impl MailCarrier {
    pub(crate) fn new(instance: MailInstance, fallback: Option<String>, doubled: bool) -> Self {
        Self {
            instance,
            transport: OnceLock::new(),
            doubled,
            fallback,
            rest: Mutex::new(Rest {
                waits: Retries::new(REST, process_seed()),
                until: None,
            }),
        }
    }

    /// Bind the transport, once: by its mailer's factory, or by the wiring where the app
    /// lists it.
    pub(crate) fn leaves_by<I: Instance>(&self, transport: Arc<dyn MailTransport<I>>) {
        self.transport.get_or_init(|| {
            let bound = Arc::clone(&transport) as Arc<dyn Any + Send + Sync>;
            BoundTransport {
                named_by_a_url: bound.is::<SmtpTransport>()
                    || bound.is::<FileTransport>()
                    || bound.is::<MemoryTransport>(),
                transport: match bound.downcast::<SmtpTransport>() {
                    Ok(smtp) => smtp,
                    Err(_) => Arc::new(OwnTransport(transport)),
                },
            }
        });
    }

    /// Whether its mails leave by a transport of the app's own: one not bound yet is one a
    /// module lists, and a test's double stands for the server the app names.
    pub(crate) fn is_the_apps(&self) -> bool {
        !self.doubled && self.transport.get().is_none_or(|it| !it.named_by_a_url)
    }

    fn bound(&self) -> Result<&dyn MailTransport, MailError> {
        self.transport.get().map(|it| &*it.transport).ok_or_else(|| {
            MailError::unavailable(
                "the app is still booting, and the transport it lists is built with its providers",
            )
        })
    }

    pub(crate) const fn instance(&self) -> &MailInstance {
        &self.instance
    }

    pub(crate) fn fallback(&self) -> Option<&str> {
        self.fallback.as_deref()
    }

    /// The transport where it is the framework's own by SMTP.
    pub(crate) fn smtp(&self) -> Option<&SmtpTransport> {
        let transport: &dyn Any = &*self.transport.get()?.transport;
        transport.downcast_ref()
    }

    /// The transport as a line names it.
    pub(crate) fn backend(&self) -> String {
        let bound = self.transport.get();
        shorten(bound.map_or("unbound", |it| it.transport.name()))
    }

    /// Hand `delivery` to the server until `cut`, the end of the `wait` the whole send
    /// was given. A mail that waited for a connection leaves it to one of the servers
    /// `left` that does not rest, where this one was found unusable meanwhile.
    pub(crate) async fn deliver(
        &self,
        delivery: &MailDelivery,
        cut: Instant,
        wait: Duration,
        left: &[&Arc<Self>],
    ) -> Result<MailReceipt, MailError> {
        self.within(cut, wait, Some(delivery.message().name()), async {
            let transport = self.bound()?;
            let Some(smtp) = self.smtp() else {
                let entered = HandingOver::entering(self, delivery.message().name())?;
                return self.noted(with_ambient(entered, transport.deliver(delivery)).await);
            };
            // Its place is held until a failure is noted, else a mail waiting for it would
            // dial the same server.
            let placed = smtp.placed(delivery).await?;
            if self.rests() && left.iter().any(|other| !other.rests()) {
                return Err(MailError::unavailable(
                    "the mail server failed another mail a moment ago, and one that did not is \
                     left to ask",
                ));
            }
            self.noted(smtp.deliver_placed(&placed, delivery).await)
        })
        .await
    }

    /// Whether the server takes a connection and the sign-in within `wait`.
    pub(crate) async fn check(&self, wait: Duration) -> Result<(), MailError> {
        let checking = async {
            let transport = self.bound()?;
            self.noted(transport.check().await)
        };
        self.within(Instant::now() + wait, wait, None, checking)
            .await
    }

    /// What `asking` answers until `cut`, a panic contained. Cut there, it notes nothing:
    /// a mail out of time says nothing of its server.
    async fn within<T>(
        &self,
        cut: Instant,
        wait: Duration,
        mail: Option<&str>,
        asking: impl Future<Output = Result<T, MailError>>,
    ) -> Result<T, MailError> {
        match within(cut.saturating_duration_since(Instant::now()), asking).await {
            Ok(answered) => answered,
            Err(Unanswered::Panicked(payload)) => {
                nest_rs_core::contained_panic!(
                    target: TARGET,
                    payload.as_ref(),
                    "the mail transport panicked",
                    instance = self.instance.name(),
                    mail,
                    backend = %self.backend(),
                );
                Err(MailError::Panicked)
            }
            Err(_) => Err(MailError::Unanswered { within: wait }),
        }
    }

    /// Whether the server could not be used a moment ago, so is asked last.
    pub(crate) fn rests(&self) -> bool {
        self.rest()
            .until
            .is_some_and(|until| Instant::now() < until)
    }

    /// Say the server did not take the mail, which goes to `next` where one is left.
    pub(crate) fn not_taken(
        &self,
        delivery: &MailDelivery,
        next: Option<&Arc<Self>>,
        failed: &MailError,
    ) {
        tracing::warn!(
            target: TARGET,
            instance = self.instance.name(),
            backend = %self.backend(),
            fallback = next.map(|next| next.instance.label()),
            mail = delivery.message().name(),
            message_id = %delivery.message_id(),
            error = %error_message(failed),
            "the mail server did not take the mail",
        );
    }

    /// What the server `answered`: it rests where it could not be used, and rests no more
    /// where it took a word on the mail.
    fn noted<T>(&self, answered: Result<T, MailError>) -> Result<T, MailError> {
        let mut rest = self.rest();
        match answered {
            Ok(_) | Err(MailError::Transient(_) | MailError::Permanent(_)) => {
                rest.waits.reset();
                rest.until = None;
            }
            // Sends failing together count once.
            Err(MailError::Unavailable(_)) if rest.until.is_none_or(|it| it <= Instant::now()) => {
                rest.until = Some(Instant::now() + rest.waits.next_wait());
            }
            Err(_) => {}
        }
        drop(rest);
        answered
    }

    fn rest(&self) -> MutexGuard<'_, Rest> {
        self.rest.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_core::TaskContext;

    use super::*;

    #[tokio::test]
    async fn what_a_transport_hands_over_reaches_a_task_and_no_commit_s_listener() {
        let handing_over = HandingOver(vec![(1, "WelcomeMail".to_owned())]);
        with_ambient(Arc::new(handing_over), async {
            let stands = async || ambient::<HandingOver>().is_some();
            for (into, stood) in [(Continuation::Task, true), (Continuation::Commit, false)] {
                let carried = TaskContext::capture(into).carry(stands());
                assert_eq!(carried.await, stood, "{into:?}");
            }
        })
        .await;
    }
}
