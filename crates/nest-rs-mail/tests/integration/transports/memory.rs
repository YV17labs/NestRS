use nest_rs_core::Container;
use nest_rs_mail::{MailConfig, MailModule, Mailer};
use nest_rs_testing::{HeadlessApp, LogCapture};

use crate::{WELCOME, sending};

fn mailer(container: &Container) -> std::sync::Arc<Mailer> {
    container.get::<Mailer>().expect("the module provides it")
}

#[tokio::test]
async fn memory_accepts_every_mail_under_a_test_profile() {
    let logs = LogCapture::install();
    let app = HeadlessApp::builder()
        .provide(MailConfig {
            url: "memory:///".into(),
            ..sending()
        })
        .module::<MailModule>()
        .build_headless()
        .await
        .expect("memory boots with no server");
    let receipt = mailer(app.container())
        .send(WELCOME.to("ada@acme.test").expect("a mail"))
        .await
        .expect("accepted");
    assert_eq!(receipt.backend_id(), None);
    let checked = mailer(app.container()).check().await;
    checked.expect("no server to ask");
    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.field("backend").as_deref(), Some("memory"));
    assert_eq!(line.field("backend_id"), None);
}
