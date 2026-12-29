use std::any::Any;
use std::sync::Arc;

use nest_rs_core::{Instance, Unnamed, async_trait};

use crate::{MailDelivery, MailError, MailReceipt};

/// What hands a mail to a mail server: SMTP by default, or a vendor's own way.
///
/// A vendor writes [`deliver`](Self::deliver) and [`check`](Self::check). Bound in the
/// app's `providers`, `Foo as dyn MailTransport` takes the place of the one the URL names,
/// and `Foo as dyn MailTransport<Newsletter>` a named mailer's. One type serving two
/// mailers implements the trait for every `I: Instance` and is listed under both:
/// [`close`](Self::close) then runs once for each.
///
/// `Mailer` holds the call within the send's bound, contains its panic and files the
/// one line a sent mail is: a transport returns its failure and logs nothing.
///
/// A transport opened with a wait is declared by a hand-written module, whose
/// `provide_declared_factory` takes [`BACKEND_REMEDY`].
///
/// ```
/// use nest_rs_core::{async_trait, injectable, module};
/// use nest_rs_mail::{MailDelivery, MailError, MailModule, MailReceipt, MailTransport};
///
/// #[injectable]
/// pub struct AcmeMailTransport;
///
/// #[async_trait]
/// impl MailTransport for AcmeMailTransport {
///     async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
///         Ok(MailReceipt::new(delivery).with_backend_id("acme-42"))
///     }
///
///     async fn check(&self) -> Result<(), MailError> {
///         Ok(())
///     }
/// }
///
/// #[module(imports = [MailModule], providers = [AcmeMailTransport as dyn MailTransport])]
/// pub struct AppModule;
/// ```
#[async_trait]
pub trait MailTransport<I: Instance = Unnamed>: Any + Send + Sync {
    /// Hand `delivery` over to every recipient or to none, and answer
    /// [`MailReceipt::new`] of it, with the identifier its server gave the mail where it
    /// gave one. A failure quotes no address and nothing the mail holds, and says what
    /// became of the mail:
    ///
    /// - [`MailError::permanent`]: the server refused it for good;
    /// - [`MailError::transient`]: the server refused it for now;
    /// - [`MailError::unavailable`]: the server could not be used, and the mail
    ///   cannot have left;
    /// - [`MailError::unconfirmed`]: it was handed over and no answer came.
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError>;

    /// Reach the server and sign in to it as a mail would, sending nothing; a failure is
    /// [`deliver`](Self::deliver)'s, and quotes as little.
    async fn check(&self) -> Result<(), MailError>;

    /// The name a line reports this transport under; defaults to the
    /// implementor's type name, which a line says without its path.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Let go of what the transport holds open, as the app closes: what a listed one
    /// injects is still open, and closes after it.
    async fn close(&self) -> Result<(), MailError> {
        Ok(())
    }
}

/// The transport of `I`'s mailer, as another seam of the port asks it.
pub(crate) struct OwnTransport<I: Instance>(pub(crate) Arc<dyn MailTransport<I>>);

// Each method handed on: one left to its default would answer for this adapter.
#[async_trait]
impl<I: Instance, J: Instance> MailTransport<J> for OwnTransport<I> {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        self.0.deliver(delivery).await
    }

    async fn check(&self) -> Result<(), MailError> {
        self.0.check().await
    }

    fn name(&self) -> &'static str {
        self.0.name()
    }

    async fn close(&self) -> Result<(), MailError> {
        self.0.close().await
    }
}

/// What the boot says when two bindings both declared a transport, shared with
/// every vendor's as part of the contract.
pub const BACKEND_REMEDY: &str = "Import exactly one mail transport binding for each mailer: with \
                                  none, `nest_rs::mail::MailModule` sends by SMTP through the \
                                  server its URL names.";

/// The one transport a test's capture puts under every mailer the app opens.
pub struct SeatedTransport(pub Arc<dyn MailTransport>);
