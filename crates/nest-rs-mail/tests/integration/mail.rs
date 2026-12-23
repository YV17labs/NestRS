use std::fmt::{self, Display};

use nest_rs_core::Secret;
use nest_rs_mail::{Mail, MailError, MailSecretMessage, Mailbox, mail};

#[mail(
    subject = "Your post \"{title}\" is published",
    text = "Hello {author},\n\n{title:>10}|{reads:04}|{{braces}}|{author}\n"
)]
struct PostPublishedMail {
    author: String,
    title: String,
    reads: u32,
}

fn published() -> PostPublishedMail {
    PostPublishedMail {
        author: "Ada".into(),
        title: "Engines".into(),
        reads: 42,
    }
}

#[test]
fn the_subject_and_the_text_are_read_off_the_fields() {
    let message = published().to("Ada <ada@acme.test>").expect("a mail");
    assert_eq!(message.name(), "PostPublishedMail");
    assert_eq!(<PostPublishedMail as Mail>::NAME, "PostPublishedMail");
    assert_eq!(message.to().address(), "ada@acme.test");
    assert_eq!(message.subject(), "Your post \"Engines\" is published");
    assert_eq!(
        message.text(),
        "Hello Ada,\n\n   Engines|0042|{braces}|Ada\n"
    );
}

#[test]
fn an_address_is_a_mailbox_or_a_text() {
    let mailbox: Mailbox = "ada@acme.test".parse().expect("an address");
    let owned = String::from("ada@acme.test");
    for message in [
        published().to("ada@acme.test"),
        published().to(&owned),
        published().to(owned.clone()),
        published().to(mailbox.clone()),
    ] {
        assert_eq!(message.expect("a mail").to(), &mailbox);
    }
    let refused = published()
        .to("ada@acme.test\r\nBcc: eve@evil.test")
        .expect_err("an injected header");
    assert!(matches!(
        refused,
        MailError::Invalid {
            part: "address",
            ..
        }
    ));
}

#[mail(subject = "{subject}", text = "{address} {self_} {type}")]
struct OddlyNamedMail<'a> {
    subject: &'a str,
    address: &'a str,
    self_: u8,
    r#type: &'a str,
}

#[test]
fn a_field_is_read_under_any_name_and_a_lifetime_is_kept() {
    let message = OddlyNamedMail {
        subject: "S",
        address: "A",
        self_: 7,
        r#type: "T",
    }
    .to("ada@acme.test")
    .expect("a mail");
    assert_eq!((message.subject(), message.text()), ("S", "A 7 T"));
}

#[mail(subject = "Order", text = "{total}")]
struct OrderMail<T>
where
    T: Display,
{
    total: T,
}

#[mail(
    subject = "Maintenance tonight",
    text = "The service stops at midnight."
)]
struct MaintenanceMail;

#[test]
fn a_generic_struct_and_a_unit_one_are_mails() {
    let order = OrderMail { total: 12.5 }
        .to("ada@acme.test")
        .expect("a mail");
    assert_eq!((order.name(), order.text()), ("OrderMail", "12.5"));
    let notice = MaintenanceMail.to("ada@acme.test").expect("a mail");
    assert_eq!(notice.text(), "The service stops at midnight.");
}

#[test]
fn a_line_break_in_a_field_the_subject_writes_is_refused() {
    let mut mail = published();
    mail.title = "Engines\r\nBcc: eve@evil.test".into();
    let refused = mail.to("ada@acme.test").expect_err("an injected header");
    assert_eq!(
        refused.to_string(),
        "the mail's subject holds a control character"
    );
}

#[mail(subject = "{title:\n>8}", text = "Hello")]
struct PaddedMail {
    title: &'static str,
}

#[test]
fn a_fill_no_subject_holds_is_refused_where_it_is_written() {
    let whole = PaddedMail { title: "Invoices" }
        .to("ada@acme.test")
        .expect("a mail");
    assert_eq!(whole.subject(), "Invoices");
    let refused = PaddedMail { title: "Order" }
        .to("ada@acme.test")
        .expect_err("a fill the subject cannot hold");
    assert_eq!(
        refused.to_string(),
        "the mail's subject holds a control character"
    );
}

struct Unwritable;

impl Display for Unwritable {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        Err(fmt::Error)
    }
}

#[test]
fn a_field_that_cannot_be_written_is_a_refusal_and_no_panic() {
    let refused = OrderMail { total: Unwritable }
        .to("ada@acme.test")
        .expect_err("unwritable");
    assert_eq!(
        refused.to_string(),
        "the mail's text holds a value that could not be written"
    );
}

#[mail(
    subject = "Reset your password",
    text = "Hello {name}, open https://acme.test/reset/{token}",
    secrets(token)
)]
struct PasswordResetMail {
    name: String,
    token: Secret<String>,
}

#[test]
fn a_mail_revealing_a_secret_takes_copies_a_sender_and_a_reply_address_and_stays_one() {
    let sent: Result<MailSecretMessage, MailError> = PasswordResetMail {
        name: "Ada".into(),
        token: "t0k3n".into(),
    }
    .to("ada@acme.test")
    .and_then(|mail| mail.with_cc("bob@acme.test"))
    .and_then(|mail| mail.with_bcc("eve@acme.test"))
    .and_then(|mail| mail.with_reply_to("help@acme.test"))
    .and_then(|mail| mail.with_from("Acme <news@acme.test>"));
    let printed = format!("{sent:?} {sent:#?}");
    for marked in ["t0k3n", "Ada", "acme"] {
        assert!(!printed.contains(marked), "{printed}");
    }

    let sent = sent.expect("a mail");
    let mail = sent.expose_secret();
    let addresses = |list: &[Mailbox]| {
        list.iter()
            .map(|mailbox| mailbox.address().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(addresses(mail.cc()), ["bob@acme.test"]);
    assert_eq!(addresses(mail.bcc()), ["eve@acme.test"]);
    assert_eq!(
        mail.reply_to().map(Mailbox::address),
        Some("help@acme.test")
    );
    assert_eq!(mail.from().map(Mailbox::address), Some("news@acme.test"));
    assert_eq!(mail.text(), "Hello Ada, open https://acme.test/reset/t0k3n");
}
