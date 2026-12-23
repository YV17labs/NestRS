use nest_rs_core::async_trait;

use crate::{MailDelivery, MailError};

/// What hands a mail to a mail server: SMTP by default, or a vendor's own way.
///
/// A vendor writes [`deliver`](Self::deliver) and binds its type as the declared
/// `dyn MailTransport`, which supersedes the one the URL names. `Mailer` holds
/// the call within the send's bound, contains its panic and files the one line a
/// sent mail is: a transport returns its failure and logs nothing.
#[async_trait]
pub trait MailTransport: Send + Sync + 'static {
    /// Hand `delivery` over to every recipient or to none. A failure says
    /// whether sending again could end otherwise, [`MailError::permanent`] or
    /// [`MailError::transient`], and quotes no address and nothing the mail
    /// holds.
    async fn deliver(&self, delivery: &MailDelivery) -> Result<(), MailError>;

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
pub const BACKEND_REMEDY: &str = "Import exactly one mail transport binding: with none, \
                                  `nest_rs::mail::MailModule` sends by SMTP through the server \
                                  its URL names.";
