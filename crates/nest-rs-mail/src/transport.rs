use std::any::Any;
use std::sync::Arc;

use nest_rs_core::async_trait;

use crate::{MailDelivery, MailError};

/// What hands a mail to a mail server: SMTP by default, or a vendor's own way.
///
/// A vendor writes [`deliver`](Self::deliver) and [`check`](Self::check), and binds its
/// type as the declared `dyn MailTransport`, which supersedes the one the URL names;
/// for a named mailer it declares an `Instanced<Newsletter, Arc<dyn MailTransport>>`.
/// `Mailer` holds the call within the send's bound, contains its panic and files the
/// one line a sent mail is: a transport returns its failure and logs nothing.
#[async_trait]
pub trait MailTransport: Any + Send + Sync {
    /// Hand `delivery` over to every recipient or to none. A failure quotes no
    /// address and nothing the mail holds, and says what became of the mail:
    ///
    /// - [`MailError::permanent`]: the server refused it for good;
    /// - [`MailError::transient`]: the server refused it for now;
    /// - [`MailError::unavailable`]: the server could not be used, and the mail
    ///   cannot have left;
    /// - [`MailError::unconfirmed`]: it was handed over and no answer came.
    async fn deliver(&self, delivery: &MailDelivery) -> Result<(), MailError>;

    /// Reach the server and sign in to it as a mail would, sending nothing; a failure is
    /// [`deliver`](Self::deliver)'s, and quotes as little.
    async fn check(&self) -> Result<(), MailError>;

    /// The name a line reports this transport under; defaults to the
    /// implementor's type name, which a line says without its path.
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }

    /// Let go of what the transport holds open, as the app closes.
    async fn close(&self) -> Result<(), MailError> {
        Ok(())
    }
}

/// What the boot says when two bindings both declared a transport, shared with
/// every vendor's as part of the contract.
pub const BACKEND_REMEDY: &str = "Import exactly one mail transport binding for each mailer: with \
                                  none, `nest_rs::mail::MailModule` sends by SMTP through the \
                                  server its URL names.";

/// The one transport a test's capture puts under every mailer the app opens.
pub struct SeatedTransport(pub Arc<dyn MailTransport>);
