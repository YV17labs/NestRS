//! The mails an app sends, and pushes beside `queue`, kept in place of leaving
//! (feature `mail`).

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use anyhow::{Result, ensure};
use nest_rs_core::{Container, async_trait};
use nest_rs_mail::__private::SeatedTransport;
use nest_rs_mail::{
    Mail, MailDelivery, MailError, MailMessage, MailReceipt, MailTransport, Mailbox,
};

use crate::TestAppBuilder;
use crate::app::Kept;

impl TestAppBuilder {
    /// Keep every mail the app's mailers send in place of handing it to a mail
    /// server, whatever a URL names or a vendor binds, and, with the `queue` feature,
    /// every mail it pushes on a mailer's queue: once filed, so after the commit of
    /// the unit that pushed it and never on a rollback. A test reads them through
    /// the app's `mail()`, and follows a link of one by its words
    /// ([`MailMessage::link`]). A mail pushed while the app builds is not recorded.
    ///
    /// A transport the app lists is not built, and neither its config nor what it
    /// injects is asked for, unless a provider the app builds injects it by its own
    /// type or another trait: it is then built as in production, and no mail goes to it.
    /// Where the app sets a DKIM key, a sender outside the key's domain is refused here
    /// even over a transport of the app's own, which signs nothing and would let it leave.
    ///
    /// The boot refuses an app that neither sends nor pushes, and one sharing
    /// its `Jobs` with an app captured already.
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use nest_rs_core::{injectable, module};
    /// # use nest_rs_mail::{MailError, MailModule, Mailer, mail};
    /// # use nest_rs_testing::HeadlessApp;
    /// #[mail(subject = "Your code", text = "Your code is {code}")]
    /// struct SignInCodeMail {
    ///     code: u32,
    /// }
    ///
    /// #[injectable]
    /// struct SignInService {
    ///     #[inject]
    ///     mailer: Arc<Mailer>,
    /// }
    ///
    /// impl SignInService {
    ///     async fn send_code(&self, email: &str) -> Result<(), MailError> {
    ///         self.mailer.send(SignInCodeMail { code: 42 }.to(email)?).await?;
    ///         Ok(())
    ///     }
    /// }
    ///
    /// #[module(imports = [MailModule], providers = [SignInService])]
    /// struct SignInModule;
    /// # #[nest_rs_core::main]
    /// # async fn main() -> anyhow::Result<()> {
    ///
    /// let app = HeadlessApp::builder()
    ///     .module::<SignInModule>()
    /// #   .provide(nest_rs_mail::MailConfig {
    /// #       from: Some("no-reply@acme.test".parse()?),
    /// #       ..Default::default()
    /// #   })
    ///     .mail_capture()
    ///     .build_headless()
    ///     .await?;
    /// let sign_in = app.container().get::<SignInService>().expect("provided");
    /// sign_in.send_code("ada@acme.test").await?;
    /// let mail = app.mail().assert_sent::<SignInCodeMail>("ada@acme.test");
    /// assert_eq!(mail.text(), "Your code is 42");
    /// # Ok(())
    /// # }
    /// ```
    pub fn mail_capture(self) -> Self {
        let capture = MailCapture::default();
        self.provide(capture.clone())
            .provide(SeatedTransport(Arc::new(capture)))
    }
}

/// The mails an app booted with
/// [`mail_capture`](TestAppBuilder::mail_capture) sent, and pushed beside the
/// `queue` feature, read by the type declaring them.
///
/// An assertion names the address it was given and no other, and counts the
/// mails by type alone. A recipient is any of a mail's: written to, in copy or
/// in blind copy. An assertion answers its mail, which a test leaves unread with
/// `let _ =`: a [`MailMessage`] dropped in silence is a mail never sent.
#[derive(Clone, Default)]
pub struct MailCapture {
    kept: Arc<Mutex<Captured>>,
}

impl nest_rs_core::ProviderResidency for MailCapture {
    const SINGLETON: bool = true;
}

#[derive(Default)]
struct Captured {
    sent: Vec<MailMessage>,
    /// What the next mails fail with, the first one first.
    failures: VecDeque<MailError>,
    #[cfg(feature = "queue")]
    pushed: Vec<serde_json::Value>,
}

impl MailCapture {
    /// Every `M` sent, in order.
    pub fn sent<M: Mail>(&self) -> Vec<MailMessage> {
        of::<M>(&self.kept().sent)
    }

    /// The one `M` sent to `to`.
    ///
    /// # Panics
    ///
    /// Where none or several were sent to it, and where `to` is no address.
    #[track_caller]
    pub fn assert_sent<M: Mail>(
        &self,
        to: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> MailMessage {
        one::<M>(&self.kept().sent, to, "sent")
    }

    /// No `M` was sent to `to`.
    ///
    /// # Panics
    ///
    /// Where one was, and where `to` is no address.
    #[track_caller]
    pub fn assert_not_sent<M: Mail>(&self, to: impl TryInto<Mailbox, Error: Into<MailError>>) {
        none::<M>(&self.kept().sent, to, "sent");
    }

    /// No mail was sent, to anyone.
    ///
    /// # Panics
    ///
    /// Where one was.
    #[track_caller]
    pub fn assert_nothing_sent(&self) {
        nothing(&self.kept().sent, "sent");
    }

    /// Fail the next mail with `error`, or the one after those already asked to
    /// fail. A mail that fails was not sent.
    pub fn fail_next(&self, error: MailError) {
        self.kept().failures.push_back(error);
    }

    /// The capture the booted app in `container` was given, refused where the app
    /// has nothing it could record.
    pub(crate) fn seated(container: &Container) -> Result<Option<Arc<Self>>> {
        let Some(capture) = container.get::<Self>() else {
            return Ok(None);
        };
        let sends = nest_rs_mail::__private::sends(container);
        #[cfg(feature = "queue")]
        if let Some(jobs) = container.get::<nest_rs_queue::Jobs>() {
            capture.record_pushes(&jobs)?;
        } else {
            ensure!(
                sends,
                "mail_capture records the mails an app sends or pushes, and this app provides \
                 neither `Mailer` nor `Jobs`: import `MailModule`, `MailQueueModule` or the queue \
                 backend its pushes go through"
            );
        }
        #[cfg(not(feature = "queue"))]
        ensure!(
            sends,
            "mail_capture records the mails an app sends, and this app provides no `Mailer`: \
             import `MailModule`"
        );
        Ok(Some(capture))
    }

    fn kept(&self) -> MutexGuard<'_, Captured> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(feature = "queue")]
impl MailCapture {
    /// Every `M` pushed on a mailer's queue, in the order they were filed, one
    /// cancelled since included.
    ///
    /// # Panics
    ///
    /// Where a job pushed on such a queue is no mail.
    #[track_caller]
    pub fn pushed<M: Mail>(&self) -> Vec<MailMessage> {
        of::<M>(&self.pushed_mails())
    }

    /// The one `M` pushed to `to`, which leaves once a worker sends it.
    ///
    /// # Panics
    ///
    /// Where none or several were pushed to it, and as [`pushed`](Self::pushed)
    /// does.
    #[track_caller]
    pub fn assert_pushed<M: Mail>(
        &self,
        to: impl TryInto<Mailbox, Error: Into<MailError>>,
    ) -> MailMessage {
        one::<M>(&self.pushed_mails(), to, "pushed")
    }

    /// No `M` was pushed to `to`.
    ///
    /// # Panics
    ///
    /// Where one was, and as [`pushed`](Self::pushed) does.
    #[track_caller]
    pub fn assert_not_pushed<M: Mail>(&self, to: impl TryInto<Mailbox, Error: Into<MailError>>) {
        none::<M>(&self.pushed_mails(), to, "pushed");
    }

    /// No mail was pushed, to anyone.
    ///
    /// # Panics
    ///
    /// Where one was, and as [`pushed`](Self::pushed) does.
    #[track_caller]
    pub fn assert_nothing_pushed(&self) {
        nothing(&self.pushed_mails(), "pushed");
    }

    #[track_caller]
    fn pushed_mails(&self) -> Vec<MailMessage> {
        use serde::Deserialize as _;

        let kept = self.kept();
        let mut mails = Vec::with_capacity(kept.pushed.len());
        for payload in &kept.pushed {
            // The decode error may quote the payload, so it is not said.
            let Ok(mail) = MailMessage::deserialize(payload) else {
                panic!("a job pushed on the mail queue is no mail")
            };
            mails.push(mail);
        }
        mails
    }

    fn record_pushes(&self, jobs: &nest_rs_queue::Jobs) -> Result<()> {
        let capture = self.clone();
        let seated = nest_rs_queue::__private::set_push_recorder(
            jobs,
            Arc::new(move |receipt, payload| {
                if nest_rs_mail::__private::is_mail_queue(receipt.queue().as_str()) {
                    capture.kept().pushed.push(payload.clone());
                }
            }),
        );
        ensure!(
            seated,
            "this app's `Jobs` is shared with an app whose capture already records its pushes: \
             boot one of the two without `mail_capture`"
        );
        Ok(())
    }
}

#[async_trait]
impl MailTransport for MailCapture {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        let mut kept = self.kept();
        if let Some(failure) = kept.failures.pop_front() {
            return Err(failure);
        }
        kept.sent.push(delivery.message().clone());
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }

    fn name(&self) -> &'static str {
        "capture"
    }
}

impl Kept {
    /// The capture of an app booted with one.
    #[track_caller]
    pub(crate) fn mail(&self) -> &MailCapture {
        self.mail
            .as_ref()
            .expect("the app was booted with no mail capture: add `.mail_capture()` to its builder")
    }
}

fn of<M: Mail>(mails: &[MailMessage]) -> Vec<MailMessage> {
    mails
        .iter()
        .filter(|mail| mail.name() == M::NAME)
        .cloned()
        .collect()
}

/// The `M`s among `mails` that `to` receives.
fn received<M: Mail>(mails: &[MailMessage], to: &Mailbox) -> Vec<MailMessage> {
    let mut received = of::<M>(mails);
    received.retain(|mail| {
        mail.to()
            .iter()
            .chain(mail.cc())
            .chain(mail.bcc())
            .any(|recipient| recipient.address() == to.address())
    });
    received
}

#[track_caller]
fn one<M: Mail>(
    mails: &[MailMessage],
    to: impl TryInto<Mailbox, Error: Into<MailError>>,
    how: &str,
) -> MailMessage {
    let to = parsed(to);
    let mut found = received::<M>(mails, &to);
    let count = found.len();
    match found.pop() {
        Some(mail) if count == 1 => mail,
        _ => panic!(
            "expected exactly one `{}` {how} to {}, found {count} — {}",
            M::NAME,
            to.address(),
            so_far(mails, how),
        ),
    }
}

#[track_caller]
fn none<M: Mail>(
    mails: &[MailMessage],
    to: impl TryInto<Mailbox, Error: Into<MailError>>,
    how: &str,
) {
    let to = parsed(to);
    let count = received::<M>(mails, &to).len();
    assert!(
        count == 0,
        "expected no `{}` {how} to {}, found {count}",
        M::NAME,
        to.address(),
    );
}

#[track_caller]
fn nothing(mails: &[MailMessage], how: &str) {
    assert!(
        mails.is_empty(),
        "expected no mail {how} — {}",
        so_far(mails, how),
    );
}

#[track_caller]
fn parsed(to: impl TryInto<Mailbox, Error: Into<MailError>>) -> Mailbox {
    match to.try_into().map_err(Into::<MailError>::into) {
        Ok(mailbox) => mailbox,
        Err(refused) => panic!("the recipient an assertion names is refused: {refused}"),
    }
}

/// How many of each type `mails` holds, by name.
fn so_far(mails: &[MailMessage], how: &str) -> String {
    if mails.is_empty() {
        return format!("nothing was {how}");
    }
    let mut by_type: BTreeMap<&str, usize> = BTreeMap::new();
    for mail in mails {
        *by_type.entry(mail.name()).or_default() += 1;
    }
    let mut said = format!("{how} so far:");
    for (n, (name, count)) in by_type.into_iter().enumerate() {
        let comma = if n == 0 { "" } else { "," };
        write!(said, "{comma} `{name}` {count}").expect("a String is written");
    }
    said
}
