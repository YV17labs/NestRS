use nest_rs_core::{Instance, Unnamed, async_trait};

use crate::{MailError, MailToken};

/// Where a mailer's token comes from, for an app that signs in by a grant of its own.
///
/// Bound in the app's `providers`, it signs in the user `<PREFIX>_MAIL__USERNAME`
/// names; `Foo as dyn MailTokenSource<Newsletter>` signs in a named mailer's. It is
/// asked for a token when the one held is a minute from its end, or refused by the
/// server. A failure quotes no token. A mailer sending by a transport of the app's own asks
/// it for nothing: that transport injects it where it signs in with one. One that reaches
/// the mailer it signs in through what it injects fails the boot; one sending by a mailer
/// that falls back to it boots, and waits on its own token until
/// [`command_timeout`](crate::MailConfig::command_timeout).
///
/// The token is every mail's, so its source runs on a task of its own, for a minute at
/// most, under no caller's transaction, tenant or ability: one reading the database opens
/// a unit of its own, by `nest_rs::database::run_unit`.
///
/// ```
/// use std::time::Duration;
/// use nest_rs_core::{async_trait, injectable, module};
/// use nest_rs_mail::{MailError, MailModule, MailToken, MailTokenSource};
///
/// #[injectable]
/// pub struct VaultTokenSource;
///
/// #[async_trait]
/// impl MailTokenSource for VaultTokenSource {
///     async fn token(&self) -> Result<MailToken, MailError> {
///         let issued = String::from("what the vault answers");
///         Ok(MailToken::new(issued, Duration::from_mins(60)))
///     }
/// }
///
/// #[module(imports = [MailModule], providers = [VaultTokenSource as dyn MailTokenSource])]
/// pub struct AppModule;
/// ```
#[async_trait]
pub trait MailTokenSource<I: Instance = Unnamed>: Send + Sync + 'static {
    /// A fresh token.
    async fn token(&self) -> Result<MailToken, MailError>;
}
