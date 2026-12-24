use std::sync::Arc;

use nest_rs_config::{Environment, var_name};
use nest_rs_mail::{MailConfig, MailRedirect};
use nest_rs_testing::{HeadlessApp, LogCapture, TestAuthority};

use crate::module::block_on;
use crate::smtp_peer::SmtpPeer;
use crate::transports::smtp::{booted, certificate, dialling};
use crate::{Recorder, WELCOME, over, sending};

const REDIRECTED: &str = "every mail goes to one address, whoever it is written to";
const REAL: &str = "a staging deployment writes to its mails' real recipients";

pub(crate) fn to_qa() -> MailRedirect {
    MailRedirect::To("QA <qa@acme.test>".parse().expect("an address"))
}

/// Run `test` in a process declaring `profile`, or none.
pub(crate) fn under(profile: Option<&str>, test: impl AsyncFn()) {
    #[expect(
        clippy::result_large_err,
        reason = "figment::Jail fixes the closure's error type"
    )]
    figment::Jail::expect_with(|jail| {
        jail.clear_env();
        if let Some(profile) = profile {
            jail.set_env(Environment::var_name(), profile);
        }
        block_on(test());
        Ok(())
    });
}

/// Boot a mailer redirecting as `redirect_to` says, or what refused it.
async fn boot(redirect_to: MailRedirect) -> Result<HeadlessApp, String> {
    let config = MailConfig {
        redirect_to,
        ..sending()
    };
    over(Arc::new(Recorder::default()), config)
        .build_headless()
        .await
        .map_err(|refused| format!("{refused:#}"))
}

async fn refused(redirect_to: MailRedirect) -> String {
    let Err(refused) = boot(redirect_to).await else {
        panic!("the boot is refused");
    };
    refused
}

#[test]
fn a_staging_deployment_that_says_nothing_of_its_mails_is_refused() {
    under(Some("staging"), async || {
        let said = refused(MailRedirect::ByProfile).await;
        for part in [
            var_name("mail", "REDIRECT_TO").as_str(),
            "must be set",
            "a staging deployment says where its mails go",
        ] {
            assert!(said.contains(part), "{said}");
        }
    });
}

#[test]
fn a_production_profile_refuses_to_write_to_one_address() {
    for profile in [Some("production"), None] {
        under(profile, async || {
            let said = refused(to_qa()).await;
            for part in [var_name("mail", "REDIRECT_TO"), Environment::var_name()] {
                assert!(said.contains(&part), "{said}");
            }
            assert!(!said.contains("qa@"), "{said}");
            for boots in [MailRedirect::ByProfile, MailRedirect::Off] {
                let logs = LogCapture::install();
                boot(boots).await.expect("writes to its recipients");
                logs.expect_none(nest_rs_mail::TARGET, REAL);
            }
        });
    }
}

#[test]
fn a_redirect_is_said_once_and_so_is_a_staging_deployment_without_one() {
    for profile in ["development", "test", "staging"] {
        under(Some(profile), async || {
            let logs = LogCapture::install();
            boot(to_qa()).await.expect("one address");
            let line = logs.expect_one(nest_rs_mail::TARGET, REDIRECTED);
            assert_eq!(line.level, "info");
            assert_eq!(line.field("environment").as_deref(), Some(profile));
            assert!(!logs.quotes("qa@"));
        });
    }
    under(Some("staging"), async || {
        let logs = LogCapture::install();
        boot(MailRedirect::Off).await.expect("said");
        let line = logs.expect_one(nest_rs_mail::TARGET, REAL);
        assert_eq!(line.level, "warn");
        assert_eq!(line.field("environment").as_deref(), Some("staging"));
    });
    for profile in ["development", "test"] {
        under(Some(profile), async || {
            let logs = LogCapture::install();
            for quiet in [MailRedirect::ByProfile, MailRedirect::Off] {
                boot(quiet).await.expect("writes to its recipients");
            }
            logs.expect_none(nest_rs_mail::TARGET, REAL);
            logs.expect_none(nest_rs_mail::TARGET, REDIRECTED);
        });
    }
}

#[test]
fn a_redirected_mail_reaches_one_address_and_shows_who_it_was_written_to() {
    under(Some("staging"), async || {
        let authority = TestAuthority::new();
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        let config = MailConfig {
            redirect_to: to_qa(),
            ..dialling(&peer, &authority)
        };
        let (_app, mailer) = booted(config).await;
        let mail = WELCOME
            .to("ada@home.test")
            .and_then(|mail| mail.with_cc("bob@home.test"))
            .and_then(|mail| mail.with_bcc("eve@home.test"))
            .expect("a mail");
        mailer.send(mail).await.expect("accepted");
        let accepted = peer.messages().remove(0);
        assert_eq!(accepted.to, ["qa@acme.test"]);
        for shown in ["To: ada@home.test", "Cc: bob@home.test"] {
            assert!(accepted.data.contains(shown), "{}", accepted.data);
        }
        for hidden in ["eve", "qa@"] {
            assert!(!accepted.data.contains(hidden), "{}", accepted.data);
        }
        let named: Vec<_> = peer
            .commands()
            .concat()
            .into_iter()
            .filter(|line| line.starts_with("RCPT"))
            .collect();
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(named[0].contains("<qa@acme.test>"), "{named:?}");
    });
}
