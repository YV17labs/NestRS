//! A mail revealing a secret is sent at once: no queue stores one.

use nest_rs::mail::{MailQueue, mail};
use nest_rs::queue::Jobs;

#[mail(subject = "Your code", text = "Your code is {code}", secrets(code))]
pub struct SignInCodeMail {
    pub code: nest_rs::core::Secret<String>,
}

pub async fn push(jobs: &Jobs, mail: SignInCodeMail) -> anyhow::Result<()> {
    jobs.push(MailQueue, mail.to("ada@acme.test")?.with_reply_to("help@acme.test")?).await?;
    Ok(())
}

fn main() {}
