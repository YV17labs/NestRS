use std::fmt::{self, Display};

use nest_rs_core::Secret;
use nest_rs_mail::{Mail, MailAttachment, MailError, Mailbox, mail};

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
    assert_eq!(message.to()[0].address(), "ada@acme.test");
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
        let message = message.expect("a mail");
        assert_eq!(message.to(), std::slice::from_ref(&mailbox));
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
struct OddlyNamed<'a> {
    subject: &'a str,
    address: &'a str,
    self_: u8,
    r#type: &'a str,
}

#[test]
fn a_field_is_read_under_any_name_and_a_lifetime_is_kept() {
    let message = OddlyNamed {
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
fn a_mail_revealing_a_secret_is_written_whole_and_prints_nothing_it_holds() {
    let sent = PasswordResetMail {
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

    let mail = sent.expect("a mail");
    let addresses = |list: &[Mailbox]| {
        list.iter()
            .map(|mailbox| mailbox.address().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(addresses(mail.cc()), ["bob@acme.test"]);
    assert_eq!(addresses(mail.bcc()), ["eve@acme.test"]);
    assert_eq!(addresses(mail.reply_to()), ["help@acme.test"]);
    assert_eq!(mail.from().map(Mailbox::address), Some("news@acme.test"));
    assert_eq!(mail.text(), "Hello Ada, open https://acme.test/reset/t0k3n");
}

#[mail(
    subject = "Re: your order",
    text = "To leave: {leave}",
    unsubscribe = "{leave}",
    in_reply_to = "{thread}",
    headers("X-Order" = "{order}", "Keywords" = "billing, paid"),
    secrets(leave)
)]
struct AnswerMail<'a> {
    order: &'a str,
    leave: Secret<&'a str>,
    thread: &'a str,
}

const ANSWER: AnswerMail<'static> = AnswerMail {
    order: "42",
    leave: Secret::new("https://acme.test/leave?by=Zo\u{e9} L"),
    thread: "<1@acme.test>\r\n\t<2@home.test>",
};

#[test]
fn what_a_declaration_adds_stands_among_the_headers() {
    let headers = |mail: AnswerMail<'static>| {
        let mail = mail.to("ada@acme.test").expect("a mail");
        let headers = mail
            .headers()
            .map(|(name, value)| format!("{name}: {value}"));
        headers.collect::<Vec<_>>()
    };
    let leaving = [
        "List-Unsubscribe: <https://acme.test/leave?by=Zo%C3%A9%20L>",
        "List-Unsubscribe-Post: List-Unsubscribe=One-Click",
    ];
    assert_eq!(
        headers(ANSWER),
        [
            "In-Reply-To: <2@home.test>",
            "Keywords: billing, paid",
            leaving[0],
            leaving[1],
            "References: <1@acme.test> <2@home.test>",
            "X-Order: 42",
        ]
    );
    let blank = AnswerMail {
        order: " ",
        thread: "",
        ..ANSWER
    };
    assert_eq!(
        headers(blank),
        ["Keywords: billing, paid", leaving[0], leaving[1]]
    );
    let mail = ANSWER.to("ada@acme.test").expect("a mail");
    assert_eq!(mail.header("x-order"), Some("42"));
    assert_eq!(mail.header("X-Other"), None);
}

#[test]
fn what_no_header_holds_is_refused_without_being_quoted() {
    const NO_URL: &str = "the mail's unsubscribe is no `https` URL of 900 characters at most";
    const NO_ID: &str = "the mail's in_reply_to holds what is no message id: write each as \
                         `<id@domain>`, a space between two";
    let long = format!("https://acme.test/{}", "marked".repeat(200));
    let long_id = format!("<{}@acme.test>", "marked".repeat(200));
    let leaving = |leave| AnswerMail {
        leave: Secret::new(leave),
        ..ANSWER
    };
    let answering = |thread| AnswerMail { thread, ..ANSWER };
    let refused = [
        (leaving("http://acme.test/marked"), NO_URL),
        (leaving("mailto:marked@acme.test"), NO_URL),
        (leaving(" "), NO_URL),
        (leaving(&long), NO_URL),
        (
            leaving("https://acme.test/\r\nBcc: marked@evil.test"),
            "the mail's unsubscribe holds a control character",
        ),
        (answering("marked@acme.test"), NO_ID),
        (answering("<marked @acme.test>"), NO_ID),
        (answering("<marked@acme.test><2@acme.test>"), NO_ID),
        (answering("<marked\u{e9}@acme.test>"), NO_ID),
        (answering("<>"), NO_ID),
        (answering(&long_id), NO_ID),
        (
            AnswerMail {
                order: "42\u{85}marked",
                ..ANSWER
            },
            "the mail's header holds a control character",
        ),
    ];
    for (mail, said) in refused {
        let refused = mail.to("ada@acme.test").expect_err(said);
        assert_eq!(refused.to_string(), said);
        assert!(!format!("{refused:?}").contains("marked"), "{refused:?}");
    }
    let own_machine = leaving("http://localhost:3000/leave?who=1").to("ada@acme.test");
    assert!(own_machine.is_ok(), "{own_machine:?}");
}

#[mail(subject = "Invoice {number}", text = "It is due in thirty days.")]
struct InvoiceMail {
    invoice: MailAttachment,
    number: u32,
    terms: Option<MailAttachment>,
    receipts: Vec<MailAttachment>,
}

#[test]
fn each_field_no_key_writes_is_a_file_the_mail_carries() {
    let mail = |terms, receipts| InvoiceMail {
        invoice: MailAttachment::new("invoice.pdf", "one"),
        number: 42,
        terms,
        receipts,
    };
    let carried = |mail: InvoiceMail| {
        let mail = mail.to("ada@acme.test").expect("a mail");
        let names = mail.attachments().iter().map(|file| file.name().to_owned());
        names.collect::<Vec<_>>()
    };
    assert_eq!(carried(mail(None, Vec::new())), ["invoice.pdf"]);
    let receipts = ["a.png", "b.png"].map(|name| MailAttachment::new(name, "two"));
    let terms = MailAttachment::new("terms.txt", "three");
    assert_eq!(
        carried(mail(Some(terms), receipts.to_vec())),
        ["invoice.pdf", "terms.txt", "a.png", "b.png"]
    );
    let refused = mail(None, vec![MailAttachment::new("marked/evil", "")])
        .to("ada@acme.test")
        .expect_err("no file is so named");
    assert!(!nest_rs_testing::printed(&refused).contains("marked"));
}

/// A mail whose only file this build compiles out.
#[mail(subject = "Your draft", text = "It is kept.")]
struct DraftMail {
    #[cfg(not(test))]
    copy: MailAttachment,
}

#[test]
fn a_file_compiled_out_leaves_its_mail_without_it() {
    let mail = DraftMail {}.to("ada@acme.test").expect("a mail");
    assert!(mail.attachments().is_empty());
}
