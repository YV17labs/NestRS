use std::sync::Arc;

use nest_rs_config::Surface;
use nest_rs_core::client_operation::{
    ClientValue, PendingClientOperation, SERVER_ADDRESS, SERVER_PORT, is_recorded_here,
};
use nest_rs_core::duration_histogram::{DurationHistogram, MetricAttribute};
use nest_rs_core::{Instance, async_trait};
use url::Host;

use super::dialer::SmtpDialer;
use super::error::SmtpError;
use super::mail::SmtpMail;
use super::pool::{SmtpPlaced, SmtpPool};
use crate::backend::{Security, SmtpServer};
use crate::instance::MailInstance;
use crate::{MailConfig, MailDelivery, MailError, MailReceipt, MailTokenSource, MailTransport};

// lettre 0.11 quotes at `debug` each AUTH challenge it decodes, and every command
// and answer of a connection of its own, once anything in the binary turns its
// `tracing` on.
nest_rs_core::inventory::submit! {
    nest_rs_core::__private::LibraryClamp::new("lettre", tracing::level_filters::LevelFilter::OFF)
}

/// What the boot says when a deployment reaches its mail server in plaintext.
const PLAINTEXT_OPEN: &str = "the mail server is reached in plaintext outside a dev profile: its \
     credentials and every mail travel unencrypted";

/// Every mail handed to a mail server, from the connection it is given to the server's
/// answer.
const SMTP_CLIENT_OPERATION_DURATION: DurationHistogram = DurationHistogram::new(
    "smtp.client.operation.duration",
    "Duration of mail transactions sent to the mail server.",
    &[
        0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0, 60.0, 300.0, 600.0,
    ],
    &[
        MetricAttribute::bounded(SERVER_ADDRESS),
        MetricAttribute::bounded(SERVER_PORT),
    ],
);

/// The transport an SMTP URL names.
pub(crate) struct SmtpTransport {
    pool: SmtpPool,
    /// The server, as an operation names it.
    address: String,
    port: u16,
}

impl SmtpTransport {
    pub(crate) fn new(
        server: SmtpServer,
        config: &MailConfig,
        instance: MailInstance,
    ) -> nest_rs_config::Result<Self> {
        warn_when_open(&server, &instance);
        Ok(Self {
            address: match &server.host {
                Host::Domain(name) => name.clone(),
                Host::Ipv4(address) => address.to_string(),
                Host::Ipv6(address) => address.to_string(),
            },
            port: server.port,
            pool: SmtpPool::new(
                SmtpDialer::new(server, config, instance)?,
                config.max_connections,
            ),
        })
    }

    /// Finish the sign-in with the token source the app provides, if any: it exists only
    /// once every transport is built.
    pub(crate) fn signs_in_by(
        &self,
        source: Option<Arc<dyn MailTokenSource>>,
    ) -> nest_rs_config::Result<()> {
        let dialer = self.pool.dialer();
        let env = dialer.instance.reader();
        dialer.sign_in.by(source, &dialer.server, &env)
    }

    /// `delivery` written for the wire, once a connection is its own to take.
    pub(crate) async fn placed(
        &self,
        delivery: &MailDelivery,
    ) -> Result<SmtpPlaced<'_>, MailError> {
        // A mail that cannot be written fails without waiting.
        let mail = SmtpMail::of(delivery)?;
        Ok(self.pool.placed(mail, delivery.queued).await)
    }

    /// Hand `delivery` over by the connection it was `placed` on.
    pub(crate) async fn deliver_placed(
        &self,
        placed: &SmtpPlaced<'_>,
        delivery: &MailDelivery,
    ) -> Result<MailReceipt, MailError> {
        let pending = self.pending(delivery.message().name());
        let sent = self.pool.send(placed).await;
        if let Some(pending) = pending {
            let class = sent.as_ref().err().map(SmtpError::class);
            pending.ended(&[], class.as_deref());
        }
        sent?;
        Ok(MailReceipt::new(delivery))
    }

    /// The operation a send of `mail` is recorded as, started now; nothing where
    /// nothing would record it.
    fn pending(&self, mail: &str) -> Option<PendingClientOperation> {
        is_recorded_here().then(|| {
            PendingClientOperation::start(
                &SMTP_CLIENT_OPERATION_DURATION,
                format!("send {mail}"),
                &[
                    (SERVER_ADDRESS, ClientValue::Text(&self.address)),
                    (SERVER_PORT, ClientValue::Integer(i64::from(self.port))),
                ],
            )
        })
    }
}

#[async_trait]
impl<I: Instance> MailTransport<I> for SmtpTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        let placed = self.placed(delivery).await?;
        self.deliver_placed(&placed, delivery).await
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(self.pool.check().await?)
    }

    async fn close(&self) -> Result<(), MailError> {
        self.pool.close().await;
        Ok(())
    }

    fn name(&self) -> &'static str {
        "smtp"
    }
}

/// One `warn` when a deployment reaches its server in plaintext off this machine:
/// honoured, since its URL wrote it, and said once, where the transport is built.
fn warn_when_open(server: &SmtpServer, instance: &MailInstance) {
    if server.security == Security::Plaintext
        && !server.on_loopback()
        && let Some(environment) = Surface::Open.opened_in_deployment()
    {
        tracing::warn!(
            target: crate::TARGET,
            instance = instance.name(),
            environment = environment.as_str(),
            endpoint = %server,
            "{PLAINTEXT_OPEN}",
        );
    }
}

#[cfg(test)]
mod tests {
    use nest_rs_config::Environment;
    use nest_rs_testing::LogCapture;

    use super::*;
    use crate::backend::Backend;

    fn open(url: &str) {
        let config = MailConfig {
            url: url.into(),
            from: "no-reply@acme.test".parse().ok(),
            ..MailConfig::default()
        };
        let instance = MailInstance::of::<nest_rs_core::Unnamed>();
        let Ok(Backend::Smtp(server)) = config.backend(&instance.reader()) else {
            panic!("{url} names a server");
        };
        SmtpTransport::new(server, &config, instance).unwrap_or_else(|refused| panic!("{refused}"));
    }

    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    fn a_deployment_reaching_its_server_in_plaintext_says_it_once() {
        figment::Jail::expect_with(|jail| {
            jail.clear_env();
            for profile in ["production", "staging", ""] {
                jail.set_env(Environment::var_name(), profile);
                let logs = LogCapture::install();
                open("smtp://mail.test?tls=none");
                let line = logs.expect_one(crate::TARGET, PLAINTEXT_OPEN);
                assert_eq!(line.level, "warn");
                assert_eq!(
                    line.field("endpoint").as_deref(),
                    Some("smtp://mail.test:587")
                );
                assert_eq!(
                    line.field("environment").as_deref(),
                    Some(if profile == "staging" {
                        "staging"
                    } else {
                        "production"
                    })
                );
            }
            for (profile, url) in [
                ("production", "smtp://localhost?tls=none"),
                ("production", "smtp://127.0.0.1:2525?tls=none"),
                ("production", "smtp://mail.test"),
                ("production", "smtps://mail.test"),
                ("development", "smtp://mail.test?tls=none"),
            ] {
                jail.set_env(Environment::var_name(), profile);
                let logs = LogCapture::install();
                open(url);
                logs.expect_none(crate::TARGET, PLAINTEXT_OPEN);
            }
            Ok(())
        });
    }

    #[test]
    fn lettre_writes_nothing_unless_a_filter_names_it() {
        use nest_rs_core::__written_under as written;

        for directive in ["info", "debug", "trace"] {
            for refused in [
                written!(directive, "lettre::transport::smtp::client", ERROR),
                written!(directive, "lettre::transport::smtp::client", WARN),
                written!(directive, "lettre::transport::smtp::client", DEBUG),
            ] {
                assert!(!refused, "{directive}");
            }
        }
        assert!(written!(
            "info,lettre=debug",
            "lettre::transport::smtp::client",
            DEBUG
        ));
    }
}
