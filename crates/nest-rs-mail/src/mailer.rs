use std::any::{TypeId, type_name};
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fmt::Display;
use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use nest_rs_config::{ConfigError, ConfigModule};
use nest_rs_core::__private::{BoundKey, LifecycleHook, listed_as, shorten, typed_import};
use nest_rs_core::{
    Composition, Container, Discovered, Discovery, Instance, LifecyclePhase,
    MissingDependencyError, Unnamed, async_trait,
};
use tokio::time::Instant;
use uuid::Uuid;

use crate::carrier::MailCarrier;
use crate::signer::MailSigner;
use crate::stored_files::StoredFiles;
#[cfg(feature = "events")]
use crate::telling::MailTelling;
use crate::{
    MailConfig, MailDelivery, MailError, MailMessage, MailModule, MailReceipt, MailToken,
    MailTokenSource, MailTransport, Mailbox, MessageId, TARGET,
};

/// Sends a mail at once, through the transport it is bound to.
///
/// [`MailModule`](crate::MailModule) provides it, and `MailModule<Newsletter>` the
/// `Mailer<Newsletter>` of another server. A mail sent here leaves
/// whatever becomes of the unit of work around it; one that must commit with the
/// unit is pushed on the queue instead.
///
/// ```
/// use std::sync::Arc;
/// use nest_rs_core::injectable;
/// use nest_rs_mail::{MailError, Mailer, mail};
///
/// #[mail(subject = "Your code", text = "Your code is {code}")]
/// pub struct SignInCodeMail {
///     pub code: u32,
/// }
///
/// #[injectable]
/// pub struct SignInService {
///     #[inject]
///     mailer: Arc<Mailer>,
/// }
///
/// impl SignInService {
///     pub async fn send_code(&self, email: &str, code: u32) -> Result<(), MailError> {
///         self.mailer.send(SignInCodeMail { code }.to(email)?).await?;
///         Ok(())
///     }
/// }
/// ```
pub struct Mailer<I = Unnamed> {
    own: Arc<MailCarrier>,
    /// The servers asked after its own, in order, set once by the boot's wiring.
    fallbacks: OnceLock<Vec<Arc<MailCarrier>>>,
    from: Mailbox,
    reply_to: Option<Mailbox>,
    return_path: Option<Mailbox>,
    headers: BTreeMap<String, String>,
    redirect: Option<Mailbox>,
    signer: Option<Arc<MailSigner>>,
    /// What the storage of the app is bound as, set once by the boot's wiring.
    files: OnceLock<Arc<dyn StoredFiles>>,
    send_timeout: Duration,
    #[cfg(feature = "events")]
    telling: Arc<MailTelling>,
    marker: PhantomData<fn() -> I>,
}

/// What each mailer's module leaves in the container of an app opening it.
pub(crate) struct OpenedMailer {
    carrier: fn(&Container) -> Option<Arc<MailCarrier>>,
    #[cfg(feature = "events")]
    telling: fn(&Container) -> Option<Arc<MailTelling>>,
}

impl OpenedMailer {
    pub(crate) fn of<I: Instance>() -> Self {
        Self {
            carrier: |container| {
                let mailer = container.get::<Mailer<I>>()?;
                Some(Arc::clone(&mailer.own))
            },
            #[cfg(feature = "events")]
            telling: |container| Some(Arc::clone(&container.get::<Mailer<I>>()?.telling)),
        }
    }
}

/// The server of each mailer this app opens.
fn opened(container: &Container) -> Vec<Arc<MailCarrier>> {
    Discovery::new(container)
        .meta::<OpenedMailer>()
        .iter()
        .filter_map(|opened| (opened.meta.carrier)(container))
        .collect()
}

/// What tells the bus of the mails of each mailer this app opens.
#[cfg(feature = "events")]
pub(crate) fn tellings(container: &Container) -> Vec<Arc<MailTelling>> {
    Discovery::new(container)
        .meta::<OpenedMailer>()
        .iter()
        .filter_map(|opened| (opened.meta.telling)(container))
        .collect()
}

/// The servers the `FALLBACK` of `own` leads to, in order, refusing a name no opened
/// mailer carries and a chain that never ends.
fn fallbacks_of(
    own: &Arc<MailCarrier>,
    opened: &[Arc<MailCarrier>],
) -> nest_rs_config::Result<Vec<Arc<MailCarrier>>> {
    let mut chain = Vec::new();
    let mut last = own;
    while let Some(named) = last.fallback() {
        let refuse = |why: String| {
            let env = last.instance().reader();
            ConfigError::parse(env.var_name(MailConfig::FALLBACK.key()), why)
        };
        let Some(next) = opened.iter().find(|it| it.instance().label() == named) else {
            let labels: Vec<_> = opened.iter().map(|it| it.instance().label()).collect();
            return Err(refuse(format!(
                "names no mailer this app opens (it opens {}): import the `MailModule` of the \
                 one it names",
                labels.join(", ")
            )));
        };
        if Arc::ptr_eq(own, next) || chain.iter().any(|asked| Arc::ptr_eq(asked, next)) {
            return Err(refuse(
                "leads back to a mailer already in its chain: a chain of fallbacks ends at a \
                 mailer that names none"
                    .to_owned(),
            ));
        }
        chain.push(Arc::clone(next));
        last = next;
    }
    Ok(chain)
}

/// Whether the app in `container` opens a mailer.
pub fn sends(container: &Container) -> bool {
    !Discovery::new(container).meta::<OpenedMailer>().is_empty()
}

/// The token source of `I`'s mailer, as the transport asks it.
struct OwnSource<I: Instance>(Arc<dyn MailTokenSource<I>>);

#[async_trait]
impl<I: Instance> MailTokenSource for OwnSource<I> {
    async fn token(&self) -> Result<MailToken, MailError> {
        self.0.token().await
    }
}

/// The refusal of `I`'s mailer where nothing binds its transport: a test doubled the type a
/// module lists, and with it every key that type is listed under.
fn without_transport<I: Instance>() -> MissingDependencyError {
    // Leaked once, by a boot that ends there.
    let named = |of: &str| -> &'static str { typed_import::<I>(of).leak() };
    let port = named("dyn MailTransport");
    MissingDependencyError::new(named("MailModule"), named("Mailer"), port).with_remedy(format!(
        "A test overriding the type a module lists `as {port}` leaves none: override the trait \
         object, `override_dyn::<{port}>`."
    ))
}

/// Give `I`'s mailer what exists only once every provider does: the transport the app
/// lists, the token source it signs in by, the storage its files are read from, the bus its
/// events go on, and the servers its `FALLBACK` leads to. Then say what its mails are signed
/// with.
pub(crate) fn wire<I: Instance>(container: &Container) -> anyhow::Result<()> {
    let Some(mailer) = container.get::<Mailer<I>>() else {
        return Ok(());
    };
    let transport = container.get_dyn::<dyn MailTransport<I>>();
    let transport = transport.ok_or_else(without_transport::<I>)?;
    mailer.own.leaves_by(transport);
    if let Some(smtp) = mailer.own.smtp() {
        let source = container.get_dyn::<dyn MailTokenSource<I>>();
        smtp.signs_in_by(source.map(|source| Arc::new(OwnSource(source)) as _))?;
    }
    if let Some(files) = container.get_dyn() {
        mailer.files.get_or_init(|| files);
    }
    #[cfg(feature = "events")]
    if let Some(bus) = container.get() {
        mailer.telling.on(bus);
    }
    let fallbacks = fallbacks_of(&mailer.own, &opened(container))?;
    mailer.fallbacks.get_or_init(|| fallbacks);
    if let Some(signer) = mailer.signer() {
        signer.announce(mailer.own.instance());
    }
    Ok(())
}

/// [`wire`], for a mailer whose transport does not read its settings.
pub(crate) fn wire_and_report<I: Instance>(container: &Container) -> anyhow::Result<()> {
    wire::<I>(container)?;
    report_unread::<I>(container)
}

/// Name each setting nothing the mailer opens reads, beside a transport of the app's own:
/// one environment may serve another binary that does, so none is refused.
fn report_unread<I: Instance>(container: &Container) -> anyhow::Result<()> {
    let mailer = container.get::<Mailer<I>>();
    let Some(mailer) = mailer.filter(|mailer| mailer.own.is_the_apps()) else {
        return Ok(());
    };
    let held = ConfigModule::resolved_for::<I, MailConfig>(container)?;
    let config: &MailConfig = (*held).borrow();
    let instance = mailer.own.instance();
    for variable in config.unread(&instance.reader(), mailer.signs())? {
        tracing::warn!(
            target: TARGET,
            instance = instance.name(),
            variable = variable.as_str(),
            backend = %mailer.own.backend(),
            "nothing the mailer opens reads this setting: the app binds a transport of its own",
        );
    }
    Ok(())
}

// No wiring of `MailModule` can say it: the app may import none.
nest_rs_core::inventory::submit! {
    LifecycleHook {
        phase: LifecyclePhase::OnApplicationBootstrap,
        host: "MailModule",
        method: "report_unopened",
        declaration_index: 0,
        origin: module_path!(),
        host_type_id: TypeId::of::<MailModule>,
        present: |container| !unopened(container).is_empty(),
        run: |container| Box::pin(report_unopened(container)),
    }
}

/// Each transport neither a mailer nor another provider reads, by its key, with its marker
/// as a type writes it.
fn unopened(container: &Container) -> Vec<(TypeId, String)> {
    let composition = container.get::<Composition>();
    // `Arc<dyn MailTransport>`, and its marker before the last `>`.
    let port = type_name::<Arc<dyn MailTransport>>().trim_end_matches('>');
    let takes_none = |bound: Discovered<BoundKey>| {
        let key = bound.host_type_id?;
        let marker = bound.meta.0.strip_prefix(port)?.strip_suffix('>')?;
        let is_read = composition.as_ref().is_some_and(|it| it.reads(key));
        (!is_read).then(|| (key, shorten(marker)))
    };
    let bound = Discovery::new(container).meta::<BoundKey>();
    bound.into_iter().filter_map(takes_none).collect()
}

/// Name each transport no mail leaves by.
async fn report_unopened(container: &Container) -> anyhow::Result<()> {
    for (key, marker) in unopened(container) {
        let (transport, module) = listed_as(container, key).unzip();
        tracing::warn!(
            target: TARGET,
            mailer = format!("Mailer{marker}"),
            transport,
            module,
            import = format!("nest_rs::mail::MailModule{marker}"),
            "no module opens the mailer this transport is bound for",
        );
    }
    Ok(())
}

impl<I: nest_rs_core::Instance> nest_rs_core::ProviderResidency for Mailer<I> {
    const SINGLETON: bool = true;
}

impl<I> Mailer<I> {
    pub(crate) fn new(
        own: MailCarrier,
        config: &MailConfig,
        from: Mailbox,
        redirect: Option<Mailbox>,
        signer: Option<Arc<MailSigner>>,
        send_timeout: Duration,
    ) -> Self {
        Self {
            own: Arc::new(own),
            fallbacks: OnceLock::new(),
            from,
            reply_to: config.reply_to.clone(),
            return_path: config.return_path.clone(),
            headers: config.headers.clone(),
            redirect,
            signer,
            files: OnceLock::new(),
            send_timeout,
            #[cfg(feature = "events")]
            telling: Arc::default(),
            marker: PhantomData,
        }
    }

    /// Send `mail`, and answer the receipt of the server that took it, once it accepted
    /// it for every recipient: at most
    /// [`send_timeout`](crate::MailConfig::send_timeout).
    ///
    /// A refusal reached no recipient. Past the bound, or on a connection lost
    /// while the server answers the message, the mail may have left. The error
    /// says whether sending again could end otherwise.
    ///
    /// With the feature `events`, [`MailSentEvent`](crate::MailSentEvent) or
    /// [`MailFailedEvent`](crate::MailFailedEvent) is told, and its listeners are not
    /// waited for.
    pub async fn send(&self, mail: MailMessage) -> Result<MailReceipt, MailError> {
        let mut delivery = self.delivery(Uuid::now_v7(), mail, false);
        let sent = self.hand_over(&mut delivery, self.send_timeout).await;
        #[cfg(feature = "events")]
        self.telling.tell(&delivery, &sent);
        sent
    }

    /// Whether this mailer's own server takes a connection and the sign-in now, asked
    /// within [`send_timeout`](crate::MailConfig::send_timeout): no mail is sent, and
    /// no fallback asked.
    ///
    /// A scheduled task or an admin route calls it. The boot does not, so a mail server
    /// that is down keeps no app from starting.
    pub async fn check(&self) -> Result<(), MailError> {
        self.own.check(self.send_timeout).await
    }

    /// Send a mail the queue kept, under the Message-ID its job's id gives and within
    /// `wait`. Its listeners are told once no attempt follows.
    #[cfg(feature = "queue")]
    pub(crate) async fn send_queued(
        &self,
        attempt: &nest_rs_queue::Attempt,
        mail: MailMessage,
        wait: Duration,
    ) -> Result<(), MailError> {
        let mut delivery = self.delivery(attempt.job_id(), mail, true);
        let sent = self.hand_over(&mut delivery, wait).await;
        #[cfg(feature = "events")]
        if attempt.number() > crate::queue::RETRIES
            || sent.as_ref().err().is_none_or(MailError::is_permanent)
        {
            self.telling.tell(&delivery, &sent);
        }
        sent.map(drop)
    }

    /// `mail` as it leaves, under the Message-ID `id` gives.
    fn delivery(&self, id: impl Display, mail: MailMessage, queued: bool) -> MailDelivery {
        let from = mail.from().unwrap_or(&self.from).clone();
        let mail = mail.completed(self.reply_to.as_ref(), &self.headers);
        let address = self.redirect.as_ref();
        MailDelivery {
            message_id: MessageId::of(id, &from),
            from,
            redirected: address.map(|to| mail.redirected(to)),
            message: mail,
            return_path: self.return_path.clone(),
            signer: self.signer.clone(),
            queued,
        }
    }

    /// Hand `delivery` over within `wait`, its files read, where this mailer may send it.
    async fn hand_over(
        &self,
        delivery: &mut MailDelivery,
        wait: Duration,
    ) -> Result<MailReceipt, MailError> {
        let cut = Instant::now() + wait;
        if delivery.as_written().is_newer() {
            return Err(MailError::NewerFormat);
        }
        if self
            .signer()
            .is_some_and(|signer| !signer.covers(delivery.from()))
        {
            return Err(MailError::invalid(
                "sender",
                "stands outside the domain its mails are signed for",
            ));
        }
        let stored = self.files.get().map(AsRef::as_ref);
        delivery.read(stored, wait).await?;
        let (carrier, receipt) = self.carry(delivery, cut, wait).await?;
        let message = delivery.message();
        tracing::debug!(
            target: TARGET,
            instance = self.own.instance().name(),
            mail = message.name(),
            backend = %carrier.backend(),
            backend_id = receipt.backend_id(),
            fallback = (!self.is_own(carrier)).then(|| carrier.instance().label()),
            recipients = message.recipients().len(),
            message_id = %delivery.message_id(),
            "mail sent",
        );
        Ok(receipt)
    }

    /// Hand `delivery` to the mailer's own server, then to each one its `FALLBACK`
    /// leads to for as long as none can have taken it, all until `cut`, `wait` after the
    /// send began: the server that took it and its receipt, or what the mailer's own
    /// answered. A fallback's refusal never decides for the mail.
    async fn carry(
        &self,
        delivery: &MailDelivery,
        cut: Instant,
        wait: Duration,
    ) -> Result<(&Arc<MailCarrier>, MailReceipt), MailError> {
        let mut left: Vec<_> = self.servers().collect();
        let mut carrier = next_of(&mut left).unwrap_or(&self.own);
        let mut own = None;
        loop {
            let failed = match carrier.deliver(delivery, cut, wait, &left).await {
                Ok(receipt) => return Ok((carrier, receipt)),
                Err(failed) => failed,
            };
            let is_own = self.is_own(carrier);
            if failed.may_have_left() || (is_own && !failed.is_untaken()) {
                return Err(failed);
            }
            let next = (Instant::now() < cut).then(|| next_of(&mut left)).flatten();
            if next.is_some() || !is_own {
                carrier.not_taken(delivery, next, &failed);
            }
            if is_own {
                own = Some(failed);
            }
            let Some(next) = next else {
                return Err(own.unwrap_or(MailError::Unanswered { within: wait }));
            };
            carrier = next;
        }
    }

    /// Its own server, then each one its `FALLBACK` leads to, in order.
    fn servers(&self) -> impl Iterator<Item = &Arc<MailCarrier>> {
        std::iter::once(&self.own).chain(self.fallbacks.get().into_iter().flatten())
    }

    /// Whether a server that signs may take its mails: a transport of the app's own signs
    /// for itself.
    fn signs(&self) -> bool {
        self.servers().any(|server| !server.is_the_apps())
    }

    /// What signs its mails, where any server would.
    fn signer(&self) -> Option<&MailSigner> {
        self.signer.as_deref().filter(|_| self.signs())
    }

    fn is_own(&self, carrier: &Arc<MailCarrier>) -> bool {
        Arc::ptr_eq(carrier, &self.own)
    }

    pub(crate) const fn send_timeout(&self) -> Duration {
        self.send_timeout
    }
}

/// Take the server to ask next off `left`: the first that does not rest, read now, since
/// another mail may have found one unusable meanwhile; else the first.
fn next_of<'a>(left: &mut Vec<&'a Arc<MailCarrier>>) -> Option<&'a Arc<MailCarrier>> {
    let at = left.iter().position(|server| !server.rests()).unwrap_or(0);
    (!left.is_empty()).then(|| left.remove(at))
}
