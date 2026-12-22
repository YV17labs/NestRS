mod pool;
mod session;
mod transport;

use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::Secret;
use nest_rs_mail::{MailConfig, MailModule, Mailer};
use nest_rs_testing::{HeadlessApp, TestAuthority, TestCertificate};

use crate::sending;
use crate::smtp_peer::SmtpPeer;

/// A bound short enough to wait out, long enough for a loopback answer.
const SHORT: Duration = Duration::from_millis(400);

fn certificate(authority: &TestAuthority) -> TestCertificate {
    authority.server(&["localhost", "127.0.0.1"])
}

/// A config dialling `peer` and trusting `authority`.
fn dialling(peer: &SmtpPeer, authority: &TestAuthority) -> MailConfig {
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
fn signing_in(config: MailConfig) -> MailConfig {
    MailConfig {
        username: Secret::new("User-marked".to_owned()),
        password: Secret::new("Password-marked".to_owned()),
        ..config
    }
}

async fn booted(config: MailConfig) -> (HeadlessApp, Arc<Mailer>) {
    let app = HeadlessApp::builder()
        .provide(config)
        .module::<MailModule>()
        .build_headless()
        .await
        .unwrap_or_else(|refused| panic!("{refused:#}"));
    let mailer = app.container().get::<Mailer>().expect("provided");
    (app, mailer)
}

/// The verb of each command every session sent.
fn verbs(peer: &SmtpPeer) -> Vec<Vec<String>> {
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
