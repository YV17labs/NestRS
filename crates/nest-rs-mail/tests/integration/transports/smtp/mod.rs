mod pool;
mod session;
mod sign_in;
mod transport;

use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::Secret;
use nest_rs_mail::{MailConfig, MailModule, Mailer};
use nest_rs_testing::{HeadlessApp, TestAuthority, TestCertificate};

use crate::sending;
use crate::smtp_peer::SmtpPeer;

/// A bound the clock of the test runs out.
pub(crate) const SHORT: Duration = Duration::from_millis(400);

pub(crate) fn certificate(authority: &TestAuthority) -> TestCertificate {
    authority.server(&["localhost", "127.0.0.1"])
}

/// A config dialling `peer` and trusting `authority`.
pub(crate) fn dialling(peer: &SmtpPeer, authority: &TestAuthority) -> MailConfig {
    MailConfig {
        url: peer.url(),
        tls: if peer.url().ends_with("tls=none") {
            Default::default()
        } else {
            authority.client_tls()
        },
        ..sending()
    }
}

/// `config`, signing in.
pub(crate) fn signing_in(config: MailConfig) -> MailConfig {
    MailConfig {
        username: Secret::new("User-marked".to_owned()),
        password: Secret::new("Password-marked".to_owned()),
        ..config
    }
}

pub(crate) async fn booted(config: MailConfig) -> (HeadlessApp, Arc<Mailer>) {
    let app = HeadlessApp::builder()
        .provide(config)
        .module::<MailModule>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));
    let mailer = app.container().get::<Mailer>().expect("provided");
    (app, mailer)
}

/// How many times `verb` was sent, over every session.
pub(crate) fn heard(peer: &SmtpPeer, verb: &str) -> usize {
    let verbs = verbs(peer).concat();
    verbs.iter().filter(|said| *said == verb).count()
}

/// The verb of each command every session sent.
pub(crate) fn verbs(peer: &SmtpPeer) -> Vec<Vec<String>> {
    peer.commands()
        .iter()
        .map(|session| {
            session
                .iter()
                .map(|line| line.split([' ', ':']).next().unwrap_or_default().to_owned())
                .collect()
        })
        .collect()
}
