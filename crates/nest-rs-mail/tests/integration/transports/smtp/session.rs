use std::time::{Duration, Instant};

use nest_rs_mail::{MailConfig, MailError, MailMessage, Mailer, mail};
use nest_rs_testing::__private::StillClock;
use nest_rs_testing::{TestAuthority, printed, wait_until};

use super::{SHORT, booted, certificate, dialling, heard, signing_in, verbs};
use crate::WELCOME;
use crate::smtp_peer::{CONNECT, LINE, MESSAGE, SmtpPeer};

/// The refusal of `mail` and everything it prints, which quotes none of `held_back`.
async fn refusal_of(mailer: &Mailer, mail: MailMessage, held_back: &[&str]) -> (MailError, String) {
    let refused = mailer
        .send(mail)
        .await
        .expect_err("the mail does not leave");
    let printed = printed(&refused);
    for quoted in held_back {
        assert!(!printed.contains(*quoted), "{printed}");
    }
    (refused, printed)
}

async fn refused(mailer: &Mailer) -> (MailError, String) {
    let mail = WELCOME.to("ada@home.test").expect("a mail");
    refusal_of(mailer, mail, &["ada@", "no-reply", "marked"]).await
}

#[tokio::test]
async fn a_server_no_trusted_authority_signed_is_told_nothing() {
    let authority = TestAuthority::new();
    for peer in [
        SmtpPeer::implicit_tls(&certificate(&TestAuthority::new())).await,
        SmtpPeer::implicit_tls(&authority.server(&["mail.elsewhere.test"])).await,
        SmtpPeer::starttls(&certificate(&TestAuthority::new())).await,
        SmtpPeer::starttls(&authority.server(&["mail.elsewhere.test"])).await,
    ] {
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        let (refused, said) = refused(&mailer).await;
        assert!(matches!(refused, MailError::Unavailable(_)), "{said}");
        assert!(said.contains("the mail server's certificate"), "{said}");
        let heard = verbs(&peer).concat();
        assert!(
            heard
                .iter()
                .all(|verb| verb == "EHLO" || verb == "STARTTLS"),
            "{heard:?}"
        );
    }
}

#[tokio::test]
async fn a_server_offering_no_starttls_is_told_no_credential_and_no_mail() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::plaintext().await;
    let config = MailConfig {
        url: format!("smtp://localhost:{}", peer.port()),
        ..signing_in(dialling(&peer, &authority))
    };
    let (_app, mailer) = booted(config).await;
    let (refused, said) = refused(&mailer).await;
    assert!(!refused.is_permanent(), "{said}");
    assert!(said.contains("offers no STARTTLS"), "{said}");
    assert_eq!(verbs(&peer), [["EHLO"]]);
}

#[tokio::test]
async fn bytes_sent_in_clear_after_the_starttls_answer_drop_the_connection() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::starttls(&certificate(&authority)).await;
    peer.answers("STARTTLS", "220 go ahead\r\n250 AUTH PLAIN");
    let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
    let (refused, said) = refused(&mailer).await;
    assert!(!refused.is_permanent(), "{said}");
    assert!(said.contains("in clear"), "{said}");
    assert_eq!(verbs(&peer), [["EHLO", "STARTTLS"]]);
}

#[tokio::test]
async fn credentials_go_by_plain_and_by_login_where_the_server_takes_no_plain() {
    let authority = TestAuthority::new();
    for (offered, sent) in [("AUTH LOGIN PLAIN", 1), ("AUTH LOGIN", 3)] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.extensions(&[offered]);
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        mailer
            .send(WELCOME.to("ada@home.test").expect("a mail"))
            .await
            .expect("accepted");
        let session = peer.commands().remove(0);
        let mail = session.iter().position(|line| line.starts_with("MAIL"));
        assert_eq!(mail, Some(1 + sent), "{offered}: {}", session.len());
    }

    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.extensions(&["AUTH XOAUTH2"]);
    let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
    let (_, said) = refused(&mailer).await;
    assert!(said.contains("neither AUTH PLAIN nor AUTH LOGIN"), "{said}");
}

#[tokio::test]
async fn every_exchange_is_cut_at_its_own_bound() {
    let (clock, authority) = (StillClock::hold(), TestAuthority::new());
    let connect = SHORT;
    let command = SHORT + Duration::from_millis(100);
    for (verb, step, implicit, bound) in [
        (CONNECT, "EHLO", false, command),
        ("EHLO", "EHLO", true, command),
        ("STARTTLS", "STARTTLS", false, command),
        (CONNECT, "the TLS handshake", true, connect),
        ("AUTH", "AUTH", true, command),
        ("MAIL", "MAIL", true, command),
        ("RCPT", "RCPT", true, command),
        ("DATA", "DATA", true, command),
    ] {
        let certificate = certificate(&authority);
        let peer = if implicit {
            SmtpPeer::implicit_tls(&certificate).await
        } else {
            SmtpPeer::starttls(&certificate).await
        };
        peer.falls_silent(verb);
        let config = MailConfig {
            connect_timeout: connect,
            command_timeout: command,
            ..signing_in(dialling(&peer, &authority))
        };
        let (_app, mailer) = booted(config).await;
        let refused = clock.elapse_once(|| peer.taken(verb), refused(&mailer));
        let (refused, said) = refused.await;
        assert!(matches!(refused, MailError::Unavailable(_)), "{said}");
        assert!(
            said.contains(&format!("did not answer {step} within {bound:?}")),
            "{verb}: {said}"
        );
        assert!(peer.messages().is_empty());
    }
}

/// A bound for each answer would outlast the whole send's, which would then answer
/// in its place.
#[tokio::test]
async fn an_exchange_of_several_answers_is_cut_at_one_bound() {
    let greeting: fn(&SmtpPeer) = |peer| {
        peer.hold(CONNECT);
        peer.falls_silent("EHLO");
    };
    let signing: fn(&SmtpPeer) = |peer| {
        peer.hold("AUTH");
        peer.answers("AUTH", "334 VXNlcm5hbWU6");
        peer.falls_silent("AUTH");
    };
    let (clock, authority) = (StillClock::hold(), TestAuthority::new());
    let connected: fn(&SmtpPeer) -> bool = |peer| peer.connections() == 1;
    let signing_in_heard: fn(&SmtpPeer) -> bool = |peer| heard(peer, "AUTH") > 0;
    for (step, scripted, held) in [
        ("EHLO", greeting, connected),
        ("AUTH", signing, signing_in_heard),
    ] {
        let peer = SmtpPeer::plaintext().await;
        peer.extensions(&["AUTH LOGIN"]);
        scripted(&peer);
        let config = MailConfig {
            connect_timeout: SHORT,
            command_timeout: SHORT,
            send_timeout: SHORT * 3 / 2,
            ..signing_in(dialling(&peer, &authority))
        };
        let (_app, mailer) = booted(config).await;
        let cut = clock.elapse_once(|| peer.taken(step), refused(&mailer));
        let ((refused, said), ()) = tokio::join!(cut, async {
            clock.until(|| held(&peer)).await;
            clock.pass(SHORT * 3 / 4).await;
            peer.release();
        });
        assert!(!refused.is_permanent(), "{said}");
        assert!(
            said.contains(&format!("did not answer {step} within {SHORT:?}")),
            "{said}"
        );
    }
}

#[tokio::test]
async fn a_connection_the_server_closes_is_said_lost() {
    let authority = TestAuthority::new();
    for (verb, step) in [("STARTTLS", "STARTTLS"), ("MAIL", "MAIL")] {
        let peer = SmtpPeer::starttls(&certificate(&authority)).await;
        peer.hangs_up(verb);
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        let (refused, said) = refused(&mailer).await;
        assert!(!refused.is_permanent(), "{said}");
        assert!(said.contains(&format!("was lost at {step}")), "{said}");
        assert_eq!(peer.connections(), 1);
    }
}

#[tokio::test]
async fn the_server_is_greeted_by_the_configured_sender_s_domain() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::starttls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let own = WELCOME
        .to("ada@home.test")
        .and_then(|mail| mail.with_from("news@letters.test"))
        .expect("a mail");
    mailer.send(own).await.expect("accepted");
    let greeted: Vec<String> = peer
        .commands()
        .concat()
        .into_iter()
        .filter(|line| line.starts_with("EHLO"))
        .collect();
    assert_eq!(greeted, ["EHLO acme.test", "EHLO acme.test"]);
}

#[tokio::test]
async fn a_refusal_says_its_code_and_none_of_the_server_s_words() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.answers("MAIL", "451 <ada@home.test> Words-marked");
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let (_, said) = refused(&mailer).await;
    assert!(
        said.contains("the mail server refused MAIL with 451"),
        "{said}"
    );
}

#[tokio::test]
async fn a_server_that_is_not_there_is_said_unreachable() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let config = MailConfig {
        url: "smtps://127.0.0.1:1".into(),
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let (refused, said) = refused(&mailer).await;
    assert!(!refused.is_permanent(), "{said}");
    assert!(
        said.contains("the mail server could not be reached"),
        "{said}"
    );
}

fn three() -> MailMessage {
    WELCOME
        .to("ada@home.test")
        .and_then(|mail| mail.with_cc("bob@home.test"))
        .and_then(|mail| mail.with_bcc("eve@home.test"))
        .expect("a mail")
}

async fn refused_three(mailer: &Mailer) -> (MailError, String) {
    refusal_of(mailer, three(), &["ada@", "bob", "eve", "marked"]).await
}

/// Wait until the last session `peer` heard ended on a goodbye.
async fn told_goodbye(peer: &SmtpPeer) {
    wait_until(Duration::from_secs(5), || {
        verbs(peer)
            .last()
            .and_then(|session| session.last())
            .is_some_and(|verb| verb == "QUIT")
    })
    .await;
}

#[tokio::test]
async fn a_refused_recipient_is_named_by_its_rank_and_no_one_is_mailed() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.answers("RCPT", "250 ok");
    peer.answers("RCPT", "450 4.2.1 <bob@home.test> Words-marked");
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let (refused, said) = refused_three(&mailer).await;
    assert!(matches!(refused, MailError::Transient(_)), "{refused:?}");
    assert!(
        said.contains("the mail server refused recipient 2 of 3 with 450 4.2.1"),
        "{said}"
    );
    told_goodbye(&peer).await;
    assert_eq!(
        verbs(&peer),
        [["EHLO", "MAIL", "RCPT", "RCPT", "RCPT", "QUIT"]]
    );
    assert!(peer.messages().is_empty());
}

#[tokio::test]
async fn one_recipient_refused_for_good_refuses_the_mail_for_good() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.answers("RCPT", "450 4.2.0 later");
    peer.answers("RCPT", "550 5.1.1 never");
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let (refused, said) = refused_three(&mailer).await;
    assert!(refused.is_permanent(), "{said}");
    assert!(
        said.contains("refused recipient 1 of 3 with 450 4.2.0, recipient 2 of 3 with 550 5.1.1"),
        "{said}"
    );
}

#[tokio::test]
async fn a_refusal_heard_stands_whatever_cuts_the_asking_short() {
    let authority = TestAuthority::new();
    type Scripted = fn(&SmtpPeer);
    /// The one of `next` whose server answers nothing more.
    const SILENT: usize = 2;
    let next: [(Scripted, usize, &str); 4] = [
        (
            |peer| peer.answers("RCPT", "421 4.7.0 too many errors"),
            2,
            "refused recipient 1 of 3 with 550 5.1.1\n",
        ),
        (
            |peer| peer.hangs_up("RCPT"),
            2,
            "refused recipient 1 of 3 with 550 5.1.1\n",
        ),
        (
            |peer| peer.falls_silent("RCPT"),
            2,
            "refused recipient 1 of 3 with 550 5.1.1\n",
        ),
        (
            |peer| peer.answers("RCPT", "450 later"),
            3,
            "refused recipient 1 of 3 with 550 5.1.1, recipient 2 of 3 with 450\n",
        ),
    ];
    let clock = StillClock::hold();
    for (at, (scripted, asked, sentence)) in next.into_iter().enumerate() {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.answers("RCPT", "550 5.1.1 never");
        scripted(&peer);
        let config = MailConfig {
            command_timeout: SHORT,
            ..dialling(&peer, &authority)
        };
        let (_app, mailer) = booted(config).await;
        let silent = || at == SILENT && peer.taken("RCPT");
        let (refused, said) = clock.elapse_once(silent, refused_three(&mailer)).await;
        assert!(refused.is_permanent(), "{at}: {said}");
        assert!(said.contains(sentence), "{at}: {said}");
        assert_eq!(heard(&peer, "RCPT"), asked, "{at}");
        assert!(peer.messages().is_empty(), "{at}");
    }
}

#[tokio::test]
async fn a_failure_is_said_without_waiting_for_the_goodbye_s_answer() {
    let authority = TestAuthority::new();
    let whole = ["EHLO", "MAIL", "RCPT", "RCPT", "RCPT", "DATA", "QUIT"];
    for (verb, refused_at, heard) in [
        ("MAIL", "MAIL", &["EHLO", "MAIL", "QUIT"][..]),
        (
            "RCPT",
            "recipient 1 of 3",
            &["EHLO", "MAIL", "RCPT", "RCPT", "RCPT", "QUIT"],
        ),
        ("DATA", "DATA", &whole),
        (MESSAGE, "the message", &whole),
    ] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.answers(verb, "550 5.1.1 never");
        peer.falls_silent("QUIT");
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        let asked = Instant::now();
        let (refused, said) = refused_three(&mailer).await;
        // What waiting for the goodbye's answer would take.
        assert!(
            asked.elapsed() < MailConfig::default().command_timeout,
            "{verb}"
        );
        assert!(refused.is_permanent(), "{said}");
        assert!(
            said.contains(&format!("refused {refused_at} with 550 5.1.1")),
            "{said}"
        );
        told_goodbye(&peer).await;
        assert_eq!(verbs(&peer), [heard], "{verb}");
    }
}

/// More than the two sockets keep of a message nobody reads: a sender's keeps
/// 4 MiB at most on Linux.
const UNREAD: usize = 5 * 1024 * 1024;

#[mail(subject = "Report", text = "{lines}")]
struct ReportMail {
    lines: String,
}

fn unread() -> MailMessage {
    let line = format!("{}\n", "a".repeat(70));
    let lines = line.repeat(UNREAD / line.len() + 1);
    ReportMail { lines }.to("ada@home.test").expect("a mail")
}

#[tokio::test]
async fn a_server_that_stops_reading_is_cut_at_the_send_s_bound() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.falls_silent(LINE);
    let config = dialling(&peer, &authority);
    let bound = config.send_timeout;
    let (_app, mailer) = booted(config).await;
    let (sent, ()) = tokio::join!(
        tokio::time::timeout(4 * bound, mailer.send(unread())),
        async {
            // DATA's own bound is behind once the message is read.
            wait_until(Duration::from_secs(5), || peer.taken(LINE)).await;
            tokio::time::pause();
        }
    );
    let failed = sent.expect("bounded").expect_err("nothing is accepted");
    assert!(
        matches!(failed, MailError::Unanswered { within } if within == bound),
        "{failed:?}"
    );
}

#[tokio::test]
async fn a_refusal_given_before_the_message_s_end_is_the_answer() {
    let authority = TestAuthority::new();
    let report = unread();
    // It then closes, reads no further, or reads on.
    let next: [fn(&SmtpPeer); 3] = [
        |peer| peer.hangs_up(LINE),
        |peer| peer.falls_silent(LINE),
        |_| {},
    ];
    for (at, scripted) in next.into_iter().enumerate() {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.answers(LINE, "552 5.3.4 <ada@home.test> Words-marked");
        scripted(&peer);
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        let (refused, said) = refusal_of(&mailer, report.clone(), &["ada@", "marked"]).await;
        assert!(refused.is_permanent(), "{at}: {said}");
        assert!(
            said.contains("refused the message with 552 5.3.4"),
            "{at}: {said}"
        );
    }
}

#[tokio::test]
async fn a_refusal_says_what_became_of_the_mail_by_its_code_and_its_step() {
    let authority = TestAuthority::new();
    for (verb, reply, becomes) in [
        ("MAIL", "451 later", "Transient"),
        ("MAIL", "550 never", "Permanent"),
        ("MAIL", "530 5.7.0 sign in first", "Unavailable"),
        ("RCPT", "452 later", "Transient"),
        ("RCPT", "553 never", "Permanent"),
        ("DATA", "451 later", "Transient"),
        ("DATA", "554 never", "Permanent"),
        (MESSAGE, "452 later", "Transient"),
        (MESSAGE, "554 never", "Permanent"),
        ("AUTH", "535 5.7.8 not that password", "Unavailable"),
        ("AUTH", "454 later", "Unavailable"),
        ("EHLO", "550 never", "Unavailable"),
        (CONNECT, "554 never", "Unavailable"),
        ("MAIL", "421 closing", "Unavailable"),
        ("RCPT", "571 5.7.1 never", "Permanent"),
        (MESSAGE, "571 5.7.1 never", "Permanent"),
        ("MAIL", "471 4.7.1 later", "Transient"),
        ("MAIL", "534 5.7.9 another mechanism", "Unavailable"),
        ("RCPT", "535 5.7.8 not that password", "Unavailable"),
        (MESSAGE, "538 5.7.11 encrypt first", "Unavailable"),
    ] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.answers(verb, reply);
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        let (refused, said) = refused(&mailer).await;
        let became = format!("{refused:?}");
        assert!(became.starts_with(becomes), "{verb} {reply}: {became}");
        assert!(said.contains(&reply[..3]), "{verb} {reply}: {said}");
        assert!(peer.messages().is_empty(), "{verb} {reply}");
    }
}

#[tokio::test]
async fn an_enhanced_code_is_kept_and_the_words_after_it_are_not() {
    let authority = TestAuthority::new();
    for (reply, kept) in [
        ("550 5.1.1 <ada@home.test> unknown", "550 5.1.1"),
        ("550 4.1.1 <ada@home.test> unknown", "550"),
        ("550 5.1 <ada@home.test> unknown", "550"),
        ("550 <ada@home.test> unknown", "550"),
    ] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.answers("MAIL", reply);
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        let (_, said) = refused(&mailer).await;
        assert!(
            said.contains(&format!("refused MAIL with {kept}")) && !said.contains("unknown"),
            "{said}"
        );
        assert_eq!(said.contains("5.1.1"), kept.ends_with("5.1.1"), "{said}");
    }
}

#[tokio::test]
async fn an_answer_no_step_takes_drops_the_connection() {
    let authority = TestAuthority::new();
    for (verb, reply, why) in [
        ("DATA", "250 ok", "answered DATA with 250"),
        ("MAIL", "354 go ahead", "answered MAIL with 354"),
        (
            MESSAGE,
            "354 go ahead",
            "answered the end of the message with 354",
        ),
        ("DATA", "words", "answer to DATA could not be read"),
        ("RCPT", "650 what", "answer to RCPT could not be read"),
        ("AUTH", "354 go ahead", "answered AUTH with 354"),
        ("EHLO", "354 go ahead", "answered EHLO with 354"),
        (CONNECT, "354 go ahead", "answered EHLO with 354"),
        ("STARTTLS", "354 go ahead", "answered STARTTLS with 354"),
    ] {
        let certificate = certificate(&authority);
        let peer = if verb == "STARTTLS" {
            SmtpPeer::starttls(&certificate).await
        } else {
            SmtpPeer::implicit_tls(&certificate).await
        };
        peer.answers(verb, reply);
        let (_app, mailer) = booted(signing_in(dialling(&peer, &authority))).await;
        let (refused, said) = refused(&mailer).await;
        assert!(!refused.is_permanent(), "{said}");
        assert!(said.contains(why), "{said}");
        if ["MAIL", "RCPT", "DATA", MESSAGE].contains(&verb) {
            told_goodbye(&peer).await;
        } else {
            let heard = verbs(&peer).concat();
            assert!(
                !heard.contains(&"QUIT".to_owned()),
                "{verb} {reply}: {heard:?}"
            );
        }
        assert!(peer.messages().is_empty());
    }
}

#[tokio::test]
async fn an_address_outside_ascii_asks_the_server_to_take_it() {
    let authority = TestAuthority::new();
    let mails = || {
        [
            WELCOME.to("zoé@home.test"),
            WELCOME
                .to("ada@home.test")
                .and_then(|mail| mail.with_bcc("zoé@home.test")),
            WELCOME
                .to("ada@home.test")
                .and_then(|mail| mail.with_reply_to("zoé@acme.test")),
        ]
        .map(|mail| mail.expect("a mail"))
    };
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    for mail in mails() {
        mailer.send(mail).await.expect("the server takes it");
    }
    let asked: Vec<String> = peer
        .commands()
        .concat()
        .into_iter()
        .filter(|line| line.starts_with("MAIL"))
        .collect();
    assert_eq!(asked.len(), 3);
    for line in asked {
        assert!(line.ends_with(" SMTPUTF8 BODY=8BITMIME"), "{line}");
    }

    for offered in ["8BITMIME", "SMTPUTF8"] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.extensions(&[offered]);
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        for mail in mails() {
            let refused = mailer.send(mail).await.expect_err("it takes none");
            let said = printed(&refused);
            assert!(refused.is_permanent(), "{said}");
            assert!(said.contains("a character outside ASCII"), "{said}");
            assert!(!said.contains("zoé"), "{said}");
        }
        assert!(!verbs(&peer).concat().contains(&"MAIL".to_owned()));
        assert_eq!(peer.connections(), 3, "one for each mail refused");
    }
}

#[tokio::test]
async fn an_ascii_mail_asks_the_server_for_nothing() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let mail = WELCOME.to("Zoé <zoe@home.test>").expect("a mail");
    mailer.send(mail).await.expect("accepted");
    let asked = peer.commands().concat();
    assert!(
        asked.contains(&"MAIL FROM:<no-reply@acme.test>".to_owned()),
        "{asked:?}"
    );
}

/// The one MAIL line `peer` heard.
fn announced(peer: &SmtpPeer) -> String {
    let said = peer.commands().concat();
    let mut mails = said.into_iter().filter(|line| line.starts_with("MAIL"));
    mails.next().expect("a mail was announced")
}

#[tokio::test]
async fn a_mail_larger_than_the_server_takes_is_refused_before_mail_is_said() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.extensions(&["SIZE 200"]);
    let (_app, mailer) = booted(dialling(&peer, &authority)).await;
    let (refused, said) = refused(&mailer).await;
    assert!(refused.is_permanent(), "{said}");
    assert!(said.contains("more than the 200 the mail server"), "{said}");
    let size = said
        .split_once("the mail is ")
        .and_then(|(_, rest)| rest.split_once(" bytes"))
        .and_then(|(size, _)| size.parse::<usize>().ok());
    assert!(size.is_some_and(|size| size > 200), "{said}");
    told_goodbye(&peer).await;
    assert_eq!(verbs(&peer), [["EHLO", "QUIT"]]);
}

#[tokio::test]
async fn a_mail_s_length_is_announced_where_the_server_asks_for_it() {
    let authority = TestAuthority::new();
    for offered in ["SIZE 100000", "SIZE", "SIZE 0"] {
        let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
        peer.extensions(&[offered]);
        let (_app, mailer) = booted(dialling(&peer, &authority)).await;
        // A dot DATA doubles is counted once.
        let report = ReportMail {
            lines: ".first\n.second".to_owned(),
        };
        let mail = report.to("ada@home.test").expect("a mail");
        mailer.send(mail).await.expect("accepted");
        let size = peer.messages().remove(0).data.len();
        let line = announced(&peer);
        assert!(
            line.ends_with(&format!(" SIZE={size}")),
            "{offered}: {line}"
        );
    }
}

/// A server scans a mail before it answers: only the whole send's bound cuts it,
/// since a mail answered late and sent again is a mail sent twice.
#[tokio::test]
async fn a_mail_accepted_late_is_accepted() {
    let authority = TestAuthority::new();
    let peer = SmtpPeer::implicit_tls(&certificate(&authority)).await;
    peer.hold(MESSAGE);
    peer.answers(MESSAGE, "250 2.0.0 queued");
    let config = MailConfig {
        command_timeout: SHORT,
        ..dialling(&peer, &authority)
    };
    let (_app, mailer) = booted(config).await;
    let clock = StillClock::hold();
    let sending = tokio::spawn(async move { mailer.send(three()).await });
    clock.until(|| peer.taken(MESSAGE)).await;
    clock.pass(SHORT * 2).await;
    peer.release();
    sending.await.expect("joined").expect("accepted late");
    assert_eq!(peer.messages().len(), 1);
}
