use lettre::Message;
use lettre::address::Envelope;
use lettre::message::SinglePart;
use nest_rs_config::Surface;
use nest_rs_core::async_trait;

use super::dialer::SmtpDialer;
use super::error::SmtpError;
use super::session::SmtpSession;
use crate::backend::{Security, SmtpServer};
use crate::{MailConfig, MailDelivery, MailError, MailTransport, Mailbox};

// lettre 0.11 quotes every command and answer at `debug`, the credentials of an
// AUTH PLAIN included, once anything in the binary turns its `tracing` on.
nest_rs_core::inventory::submit! {
    nest_rs_core::__private::LibraryClamp::new("lettre", tracing::level_filters::LevelFilter::OFF)
}

/// What the boot says when a deployment reaches its mail server in plaintext.
const PLAINTEXT_OPEN: &str = "the mail server is reached in plaintext outside a dev profile: its \
     credentials and every mail travel unencrypted";

/// The transport an SMTP URL names.
pub(crate) struct SmtpTransport {
    dialer: SmtpDialer,
}

impl SmtpTransport {
    pub(crate) fn new(server: SmtpServer, config: &MailConfig) -> nest_rs_config::Result<Self> {
        warn_when_open(&server);
        Ok(Self {
            dialer: SmtpDialer::new(server, config)?,
        })
    }

    async fn hand_over(&self, mail: &Message) -> Result<(), SmtpError> {
        let mut session = SmtpSession::open(&self.dialer).await?;
        let sent = session.send(mail).await;
        if session.is_usable() {
            // The mail's own outcome is known: a goodbye left unanswered changes
            // nothing of it.
            session.quit().await.ok();
        }
        sent
    }
}

#[async_trait]
impl MailTransport for SmtpTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<(), MailError> {
        let mail = rendered(delivery)?;
        Ok(self.hand_over(&mail).await?)
    }

    fn name(&self) -> &'static str {
        "smtp"
    }
}

/// `delivery` as RFC 5322 writes it, under the envelope the server is told.
fn rendered(delivery: &MailDelivery) -> Result<Message, MailError> {
    const UNWRITABLE: MailError =
        MailError::invalid("message", "cannot be written as an RFC 5322 message");
    let mail = delivery.message();
    let recipients = mail.recipients();
    let recipients = recipients
        .into_iter()
        .map(|to| to.envelope().clone())
        .collect();
    let sender = delivery.from();
    #[expect(
        clippy::map_err_ignore,
        reason = "its one case is an envelope with no recipient"
    )]
    let envelope =
        Envelope::new(Some(sender.envelope().clone()), recipients).map_err(|_| UNWRITABLE)?;
    let mut message = Message::builder()
        .from(sender.header())
        .to(mail.to().header())
        .subject(mail.subject())
        .message_id(Some(delivery.message_id().to_string()))
        .date_now()
        .envelope(envelope);
    for copied in mail.cc() {
        message = message.cc(copied.header());
    }
    if let Some(reply_to) = mail.reply_to().map(Mailbox::header) {
        message = message.reply_to(reply_to);
    }
    #[expect(
        clippy::map_err_ignore,
        reason = "the builder's error may quote an address"
    )]
    message
        .singlepart(SinglePart::plain(mail.text().to_owned()))
        .map_err(|_| UNWRITABLE)
}

/// One `warn` when a deployment reaches its server in plaintext off this machine:
/// honoured, since its URL wrote it, and said once, where the transport is built.
fn warn_when_open(server: &SmtpServer) {
    if server.security == Security::Plaintext
        && !server.on_loopback()
        && let Some(environment) = Surface::Open.opened_in_deployment()
    {
        tracing::warn!(
            target: crate::TARGET,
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
        let Ok(Backend::Smtp(server)) = config.backend() else {
            panic!("{url} names a server");
        };
        SmtpTransport::new(server, &config).unwrap_or_else(|refused| panic!("{refused}"));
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
