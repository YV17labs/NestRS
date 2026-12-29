//! A named mailer's marker is an `#[instance]`. A transport or a token source bound for
//! any other type would compile, boot, and be asked by no mailer.

use nest_rs::core::async_trait;
use nest_rs::mail::{
    MailDelivery, MailError, MailReceipt, MailToken, MailTokenSource, MailTransport,
};

struct Newsletter;

struct Acme;

#[async_trait]
impl MailTransport<Newsletter> for Acme {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }
}

#[async_trait]
impl MailTokenSource<Newsletter> for Acme {
    async fn token(&self) -> Result<MailToken, MailError> {
        Err(MailError::unavailable("no token"))
    }
}

fn main() {}
