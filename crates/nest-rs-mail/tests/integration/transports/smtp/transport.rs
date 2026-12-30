use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use lettre::message::header::{Date, Header as _};
use nest_rs_core::client_operation::ClientOperation;
use nest_rs_mail::{MailAttachment, MailConfig, Mailbox, mail};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::{LogCapture, TestAuthority};

use super::{SHORT, booted, certificate, dialling, signing_in, verbs};
use crate::WELCOME;
use crate::smtp_peer::{MESSAGE, SmtpPeer};

/// The headers of a message, before the blank line ending them.
fn headers(data: &str) -> &str {
    data.split_once("\r\n\r\n").map_or(data, |(head, _)| head)
}

#[tokio::test]
async fn a_mail_is_delivered_by_implicit_tls_by_starttls_and_in_a_declared_plaintext() {
    let authority = TestAuthority::new();
    let certificate = certificate(&authority);
    for peer in [
        SmtpPeer::implicit_tls(&certificate).await,
        SmtpPeer::starttls(&certificate).await,
        SmtpPeer::plaintext().await,
    ] {
        let logs = LogCapture::install();
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        // The header holds whole seconds.
        let asked = SystemTime::now() - Duration::from_secs(1);
        let receipt = mailer
            .send(WELCOME.to("Ada <ada@home.test>").expect("a mail"))
            .await
            .unwrap_or_else(|refused| panic!("{}: {refused:?}", peer.url()));
        let answered = SystemTime::now();
        let id = receipt.message_id();
        assert_eq!(receipt.backend_id(), None);
        let accepted = peer.messages();
        assert_eq!(accepted.len(), 1, "{}", peer.url());
        assert_eq!(accepted[0].from, "no-reply@acme.test");
        assert_eq!(accepted[0].to, ["ada@home.test"]);
        let data = &accepted[0].data;
        for line in [
            "From: Acme <no-reply@acme.test>".to_owned(),
            "To: Ada <ada@home.test>".to_owned(),
            "Subject: Subject-marked Name-marked".to_owned(),
            format!("Message-ID: {id}"),
        ] {
            assert!(
                headers(data).lines().any(|read| read == line),
                "{line}: {data}"
            );
        }
        let written = headers(data)
            .lines()
            .find_map(|line| line.strip_prefix("Date: "))
            .unwrap_or_else(|| panic!("no Date: {data}"));
        let written = SystemTime::from(Date::parse(written).expect("a date"));
        assert!((asked..=answered).contains(&written), "{data}");
        let heard = verbs(&peer).concat();
        assert!(
            heard.contains(&"AUTH".to_owned()),
            "{}: {heard:?}",
            peer.url()
        );
        assert!(data.contains("Text-marked Name-marked"), "{data}");
        let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
        assert_eq!(line.field("backend").as_deref(), Some("smtp"));
        assert_eq!(line.field("backend_id"), None);
    }
}

#[tokio::test]
async fn a_blind_copy_is_a_recipient_no_header_names() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let mail = WELCOME
        .to("ada@home.test")
        .and_then(|mail| mail.with_cc("bob@home.test"))
        .and_then(|mail| mail.with_bcc("eve@home.test"))
        .and_then(|mail| mail.with_bcc("ada@home.test"))
        .and_then(|mail| mail.with_reply_to("help@acme.test"))
        .expect("a mail");
    mailer.send(mail).await.expect("accepted");
    let accepted = peer.messages().remove(0);
    assert_eq!(
        accepted.to,
        ["ada@home.test", "bob@home.test", "eve@home.test"],
        "each address once"
    );
    let head = headers(&accepted.data);
    assert!(head.contains("Cc: bob@home.test"), "{head}");
    assert!(head.contains("Reply-To: help@acme.test"), "{head}");
    assert!(!accepted.data.contains("eve"), "{}", accepted.data);
    assert!(!head.to_lowercase().contains("bcc:"), "{head}");
}

#[tokio::test]
async fn a_bounce_returns_to_the_configured_address_and_no_header_shows_it() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        return_path: "Bounces <bounces@mail.acme.test>".parse().ok(),
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let mail = WELCOME.to("ada@home.test").expect("a mail");
    let receipt = mailer.send(mail).await.expect("accepted");
    let id = receipt.message_id();
    let accepted = peer.messages().remove(0);
    assert_eq!(accepted.from, "bounces@mail.acme.test");
    let head = headers(&accepted.data);
    assert!(head.contains("From: Acme <no-reply@acme.test>"), "{head}");
    assert!(!head.to_lowercase().contains("bounces"), "{head}");
    assert!(id.to_string().ends_with("@acme.test>"), "{id}");
}

#[mail(
    subject = "{subject}",
    text = "Hello",
    unsubscribe = "https://acme.test/leave?by={who}",
    in_reply_to = "{thread}",
    headers("X-Order" = "{who}", "X-Note" = "{subject}")
)]
struct AnswerMail<'a> {
    subject: &'a str,
    who: u32,
    thread: &'a str,
}

/// Each header of `data` but the framework's own, unfolded.
fn added(data: &str) -> Vec<String> {
    let head = headers(data).replace("\r\n ", " ");
    let own = ["From", "Message-ID", "Date", "MIME-Version", "Content-"];
    let added = head
        .lines()
        .filter(|line| !own.iter().any(|name| line.starts_with(name)));
    added.map(str::to_owned).collect()
}

#[tokio::test]
async fn a_mail_leaves_with_its_own_headers_and_its_deployment_s_where_it_writes_none() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        reply_to: "Help <help@acme.test>".parse().ok(),
        headers: [("X-Blank", " "), ("X-Stream", "receipts"), ("x-order", "0")]
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .into(),
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let answer = AnswerMail {
        subject: "Re: Zo\u{e9}",
        who: 42,
        thread: "<1=?a?=@acme.test> <2@home.test>",
    };
    let eli = Mailbox::new("Eli  \u{c9}lan Zo\u{e9}", "eli@home.test").expect("a mailbox");
    let first = answer
        .to("ada@home.test")
        .and_then(|mail| mail.with_to(eli))
        .and_then(|mail| mail.with_reply_to("desk@acme.test"))
        .and_then(|mail| mail.with_reply_to("Desk <two@acme.test>"));
    mailer.send(first.expect("a mail")).await.expect("accepted");
    let plain = WELCOME.to("ada@home.test").expect("a mail");
    mailer.send(plain).await.expect("accepted");

    let [first, plain] = &peer.messages()[..] else {
        panic!("two mails");
    };
    assert_eq!(first.to, ["ada@home.test", "eli@home.test"]);
    assert_eq!(
        added(&first.data),
        [
            "To: ada@home.test, =?utf-8?b?RWxpICDDiWxhbiBab8Op?= <eli@home.test>",
            "Reply-To: desk@acme.test, Desk <two@acme.test>",
            "Subject:  =?utf-8?b?UmU6IFpvw6k=?=",
            "In-Reply-To: <2@home.test>",
            "List-Unsubscribe: <https://acme.test/leave?by=42>",
            "List-Unsubscribe-Post: List-Unsubscribe=One-Click",
            "References: <1=?a?=@acme.test> <2@home.test>",
            "X-Note:  =?utf-8?b?UmU6IFpvw6k=?=",
            "X-Order: 42",
            "X-Stream: receipts",
        ],
        "an answer is not said to be automatic"
    );
    assert_eq!(
        added(&plain.data),
        [
            "To: ada@home.test",
            "Reply-To: Help <help@acme.test>",
            "Subject: Subject-marked Name-marked",
            "Auto-Submitted: auto-generated",
            "X-Stream: receipts",
            "x-order: 0",
        ]
    );
}

#[tokio::test]
async fn a_subject_a_reader_would_misread_is_encoded_whole() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let subjects = [
        "=?utf-8?q?Eve?=",
        "Paid =?utf-8?b?RXZl?= today",
        "Zo\u{e9}  \u{c9}lan",
        "=?utf-8?b? \u{e9}lan",
        &"\u{e9}t".repeat(700),
        &format!("a{}b", " ".repeat(1200)),
        &"word".repeat(300),
    ];
    for subject in subjects {
        let mail = AnswerMail {
            subject,
            who: 1,
            thread: "",
        };
        let mail = mail.to("ada@home.test").expect("a mail");
        mailer.send(mail).await.expect("accepted");
        let data = peer.messages().pop().expect("a mail").data;
        assert!(
            headers(&data).lines().all(|line| line.len() <= 76),
            "{data}"
        );
        for name in ["Subject:", "X-Note:"] {
            let line = added(&data)
                .into_iter()
                .find_map(|line| line.strip_prefix(name).map(str::to_owned))
                .expect(name);
            let read: Vec<u8> = line
                .split_ascii_whitespace()
                .flat_map(|word| {
                    let word = word.strip_circumfix("=?utf-8?b?", "?=").expect("encoded");
                    let word = BASE64.decode(word).expect("base64");
                    assert!(str::from_utf8(&word).is_ok(), "a character cut in two");
                    word
                })
                .collect();
            assert_eq!(String::from_utf8(read).as_deref(), Ok(subject), "{name}");
        }
    }
}

#[tokio::test]
async fn a_long_header_its_provider_reads_is_folded_and_never_encoded() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let listed = vec!["\"ada@home.test\""; 100].join(", ");
    let read = format!("{{\"to\": [{listed}]}}");
    let mail = AnswerMail {
        subject: &read,
        who: 1,
        thread: "",
    };
    let mail = mail.to("ada@home.test").expect("a mail");
    mailer.send(mail).await.expect("accepted");
    let data = peer.messages().pop().expect("a mail").data;
    assert!(
        headers(&data).lines().all(|line| line.len() <= 76),
        "{data}"
    );
    let added = added(&data);
    assert!(added.contains(&format!("X-Note: {read}")), "{added:?}");
}

#[mail(subject = "Files", text = "{text}")]
struct FilesMail {
    text: &'static str,
    files: Vec<MailAttachment>,
}

/// The parts of the multipart `entity`, each its headers, unfolded, and its body.
fn parts(entity: &str) -> Vec<(String, String)> {
    let (head, body) = entity.split_once("\r\n\r\n").expect("a body");
    let (_, rest) = head.split_once("boundary=\"").expect("a boundary");
    let line = format!("--{}", rest.split('"').next().unwrap_or_default());
    let (parts, _) = body.split_once(&format!("\r\n{line}--")).expect("an end");
    let parts = parts.strip_prefix(&format!("{line}\r\n")).expect("a start");
    parts
        .split(&format!("\r\n{line}\r\n"))
        .map(|part| {
            let (head, body) = part.split_once("\r\n\r\n").expect("a part");
            (head.replace("\r\n ", " "), body.to_owned())
        })
        .collect()
}

#[tokio::test]
async fn a_mail_s_files_arrive_byte_for_byte_after_its_text() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let whole: Vec<u8> = (0..=255).cycle().take(1000).collect();
    // A text lettre would write in quoted-printable.
    let lines = b"date,total\n2026-12-24,42\r\n2026-12-25,43\rend".to_vec();
    let mail = FilesMail {
        text: "Two files",
        files: vec![
            MailAttachment::new("\u{e9}t\u{e9} \"1\"; a=b.pdf", whole.clone()),
            MailAttachment::new("lines", lines.clone()).with_content_type("text/csv"),
        ],
    };
    let mail = mail.to("ada@home.test").expect("a mail");
    mailer.send(mail).await.expect("accepted");
    let data = peer.messages().remove(0).data;
    assert!(data.lines().all(|line| line.len() <= 76), "{data}");
    assert!(
        headers(&data).contains("Content-Type: multipart/mixed;"),
        "{data}"
    );
    let [text, first, second] = &parts(&data)[..] else {
        panic!("three parts: {data}");
    };
    assert!(text.0.contains("Content-Type: text/plain; charset=utf-8"));
    assert_eq!(text.1, "Two files");
    for ((head, body), disposition, kind, content) in [
        (
            first,
            "attachment; filename*0*=utf-8''%C3%A9t%C3%A9%20%221%22%3B%20a%3Db.pdf",
            "application/pdf",
            whole,
        ),
        (second, "attachment; filename=\"lines\"", "text/csv", lines),
    ] {
        for line in [
            format!("Content-Disposition: {disposition}"),
            format!("Content-Type: {kind}"),
            "Content-Transfer-Encoding: base64".to_owned(),
        ] {
            assert!(head.lines().any(|read| read == line), "{line}: {head}");
        }
        let read = BASE64.decode(body.replace("\r\n", "")).expect("base64");
        assert_eq!(read, content);
    }
}

#[tokio::test]
async fn an_invitation_stands_beside_the_text_and_a_calendar_somebody_wrote_among_the_files() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let calendar = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nSUMMARY:D\u{e9}jeuner\r\n\
                    END:VCALENDAR\r\n";
    let invite = || MailAttachment::invitation(calendar);
    let send = async |files| {
        let mail = FilesMail {
            text: "Lunch",
            files,
        };
        let mail = mail.to("ada@home.test").expect("a mail");
        mailer.send(mail).await.expect("accepted");
        peer.messages().pop().expect("a mail").data
    };

    let data = send(vec![invite()]).await;
    let [either, attached] = &parts(&data)[..] else {
        panic!("two parts: {data}");
    };
    assert!(
        either.0.starts_with("Content-Type: multipart/alternative;"),
        "{data}"
    );
    let shown = parts(&format!("{}\r\n\r\n{}", either.0, either.1));
    let [text, asked] = &shown[..] else {
        panic!("the text and the calendar: {data}");
    };
    assert_eq!(text.1, "Lunch");
    assert!(
        asked
            .0
            .contains("Content-Type: text/calendar; method=REQUEST; charset=utf-8"),
        "{data}"
    );
    assert!(
        asked
            .0
            .contains("Content-Transfer-Encoding: quoted-printable")
    );
    assert_eq!(
        asked.1,
        calendar.replace('\u{e9}', "=C3=A9"),
        "its lines are whole"
    );
    assert!(
        attached.0.contains("Content-Type: application/ics"),
        "{data}"
    );
    assert!(attached.0.contains("filename=\"invite.ics\""), "{data}");
    let read = BASE64
        .decode(attached.1.replace("\r\n", ""))
        .expect("base64");
    assert_eq!(read, calendar.as_bytes());

    let kinds = |data: &str| -> Vec<String> {
        let kind = |head: &str| {
            let kind = head
                .lines()
                .find_map(|line| line.strip_prefix("Content-Type: "))?;
            Some(kind.split("; boundary").next()?.to_owned())
        };
        let parts = parts(data);
        parts.iter().filter_map(|(head, _)| kind(head)).collect()
    };
    assert_eq!(
        kinds(&send(vec![invite(), invite()]).await),
        [
            "multipart/alternative",
            "application/ics",
            "text/calendar; method=REQUEST; charset=utf-8",
        ],
        "each asks once"
    );
    let uploaded = MailAttachment::new("notes.ics", calendar);
    assert_eq!(
        kinds(&send(vec![uploaded]).await),
        ["text/plain; charset=utf-8", "text/calendar; charset=utf-8"],
        "what somebody wrote speaks for nobody"
    );
}

/// What each part of `data` is, the parts of one inside it between parentheses.
fn tree(data: &str) -> String {
    let (head, _) = data.split_once("\r\n\r\n").expect("a body");
    let head = head.replace("\r\n ", " ");
    let kind = head
        .lines()
        .find_map(|line| line.strip_prefix("Content-Type: "));
    let kind = kind
        .and_then(|kind| kind.split(';').next())
        .expect("a type");
    if !kind.starts_with("multipart/") {
        return kind.to_owned();
    }
    let parts = parts(data).into_iter();
    let parts = parts.map(|(head, body)| tree(&format!("{head}\r\n\r\n{body}")));
    format!("{kind}({})", parts.collect::<Vec<_>>().join(", "))
}

#[mail(subject = "Shown", html)]
struct ShownMail {
    code: MailAttachment,
    ticket: MailAttachment,
}

#[tokio::test]
async fn an_image_stands_beside_the_html_showing_it() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let mail = ShownMail {
        code: MailAttachment::new("c\u{f4}de.png", b"\x89PNG a code"),
        ticket: MailAttachment::new("ticket.pdf", "%PDF"),
    };
    let mail = mail.to("ada@home.test").expect("a mail");
    let html = mail.html().expect("written in HTML").to_owned();
    mailer.send(mail).await.expect("accepted");
    let data = peer.messages().pop().expect("a mail").data;
    assert_eq!(
        tree(&data),
        "multipart/mixed(multipart/alternative(text/plain, multipart/related(text/html, \
         image/png)), application/pdf)"
    );
    let data = data.replace("\r\n ", " ");
    assert!(data.contains("; type=\"text/html\""), "{data}");
    let named = data
        .lines()
        .find_map(|line| line.strip_prefix("Content-ID: <"));
    let named = named
        .and_then(|line| line.strip_suffix('>'))
        .expect("named");
    assert!(html.contains(&format!("src=\"cid:{named}\"")), "{html}");
    assert!(
        data.contains("Content-Disposition: inline; filename"),
        "{data}"
    );
}

#[mail(subject = "Both", html)]
struct BothMail {
    name: &'static str,
    files: Vec<MailAttachment>,
}

#[tokio::test]
async fn a_mail_s_html_stands_after_its_text_and_both_before_its_files() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let invite = MailAttachment::invitation("BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\n");
    for (files, said) in [
        (vec![], "multipart/alternative(text/plain, text/html)"),
        (
            vec![MailAttachment::new("a.pdf", "x")],
            "multipart/mixed(multipart/alternative(text/plain, text/html), application/pdf)",
        ),
        (
            vec![invite],
            "multipart/mixed(multipart/alternative(text/plain, text/html, text/calendar), \
             application/ics)",
        ),
    ] {
        let mail = BothMail {
            name: "Zo\u{e9}",
            files,
        }
        .to("ada@home.test")
        .expect("a mail");
        mailer.send(mail).await.expect("accepted");
        let data = peer.messages().pop().expect("a mail").data;
        assert_eq!(tree(&data), said);
        assert!(data.lines().all(|line| line.len() <= 76), "{data}");
        assert!(
            data.contains("Content-Type: text/html; charset=utf-8"),
            "{data}"
        );
    }
}

#[mail(subject = "Dots", text = "first\n.\n..second\n.")]
struct DottedMail;

/// A line holding a dot alone ends a message on the wire.
#[tokio::test]
async fn a_line_of_the_text_opening_with_a_dot_reaches_its_reader_as_written() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let mail = DottedMail.to("ada@home.test").expect("a mail");
    mailer.send(mail).await.expect("accepted");
    let data = peer.messages().remove(0).data;
    assert!(
        data.ends_with("\r\n\r\nfirst\r\n.\r\n..second\r\n.\r\n"),
        "{data:?}"
    );
}

/// What the recorder was handed of each operation: its histogram, its name, its
/// attributes and its class where it failed.
type Recorded = (String, String, Vec<(String, String)>, Option<String>);

static RECORDED: Mutex<Vec<Recorded>> = Mutex::new(Vec::new());

fn capture(operation: &ClientOperation<'_>) {
    RECORDED.lock().expect("lock").push((
        operation.duration().name().to_owned(),
        operation.name().to_owned(),
        operation
            .attributes()
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.to_string()))
            .collect(),
        operation.error_type().map(str::to_owned),
    ));
}

#[tokio::test]
async fn each_send_is_a_client_operation_named_for_the_mail_and_its_server() {
    nest_rs_core::__private::set_client_recorder(capture, true);
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        connect_timeout: SHORT / 2,
        command_timeout: SHORT / 2,
        send_timeout: SHORT,
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let clock = StillClock::hold();
    let mail = || WELCOME.to("ada@home.test").expect("a mail");
    mailer.send(mail()).await.expect("accepted");
    peer.falls_silent("MAIL");
    let cut = clock.elapse_once(|| peer.taken("MAIL"), mailer.send(mail()));
    cut.await.expect_err("silent");
    peer.answers("RCPT", "550 5.1.1 never");
    mailer.send(mail()).await.expect_err("refused");
    peer.answers("DATA", "words");
    mailer.send(mail()).await.expect_err("unreadable");
    peer.falls_silent(MESSAGE);
    let cut = clock.elapse_once(|| peer.taken(MESSAGE), mailer.send(mail()));
    cut.await.expect_err("cut by the whole bound");

    let recorded = std::mem::take(&mut *RECORDED.lock().expect("lock"));
    let classes: Vec<_> = recorded
        .iter()
        .map(|(.., class)| class.as_deref())
        .collect();
    assert_eq!(
        classes,
        [None, Some("timeout"), Some("550"), Some("_OTHER"), None]
    );
    for (histogram, name, attributes, _) in &recorded {
        assert_eq!(histogram, "smtp.client.operation.duration");
        assert_eq!(name, "send WelcomeMail");
        assert_eq!(
            *attributes,
            [
                ("server.address".to_owned(), "localhost".to_owned()),
                ("server.port".to_owned(), peer.port().to_string()),
            ]
        );
    }
}
