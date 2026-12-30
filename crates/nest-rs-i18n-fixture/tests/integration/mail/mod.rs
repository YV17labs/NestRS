//! A mail is written whole in the language of its reader, whoever sends it.

use nest_rs::core::__private::in_locale;
use nest_rs::i18n::{Locale, date, number, t};
use nest_rs::mail::{MailMessage, mail};
use nest_rs::prelude::*;
use nest_rs::testing::TestApp;

const TO: &str = "ada@acme.test";

#[mail(
    subject = t!("mails.welcome", name, count = orders.len()),
    html
)]
struct WelcomeMail<'a> {
    locale: Option<Locale>,
    name: &'a str,
    orders: Vec<u32>,
    since: nest_rs::i18n::FormattedDate,
}

#[mail(subject = t!("mails.code"), text = t!("mails.typed", code = code), secrets(code))]
struct CodeMail {
    locale: Locale,
    code: nest_rs::core::Secret<String>,
}

/// Written in one language, so read by no field.
#[mail(subject = "Your invoice", text = "Due by {day}, {total} EUR")]
struct InvoiceMail {
    day: nest_rs::i18n::FormattedDate,
    total: nest_rs::i18n::FormattedNumber,
}

#[module]
struct MailsModule;

fn locale(tag: &str) -> Locale {
    Locale::matching(tag).expect("the app speaks it")
}

fn welcome(reader: Option<&str>) -> MailMessage {
    let mail = WelcomeMail {
        locale: reader.map(locale),
        name: "Ada & <b>",
        orders: vec![1, 2],
        since: date(chrono::NaiveDate::from_ymd_opt(2026, 12, 28).expect("a day")),
    };
    mail.to(TO).expect("a mail")
}

/// What an account's column holds, given as it is.
#[mail(subject = t!("mails.code"), text = t!("mails.code"))]
struct SavedMail<'a> {
    locale: Option<&'a str>,
}

/// The same, owned and never missing.
#[mail(subject = t!("mails.code"), text = t!("mails.code"))]
struct OwnedMail {
    locale: String,
}

#[tokio::test]
async fn a_saved_tag_says_what_its_reader_reads_and_one_the_app_does_not_speak_its_default() {
    let _app = TestApp::for_module::<MailsModule>().await.expect("boots");
    for (saved, subject) in [
        (Some("fr"), "Votre code"),
        (Some("fr_BE"), "Votre code"),
        (Some("de"), "Your code"),
        (None, "Your code"),
    ] {
        let mail = SavedMail { locale: saved };
        assert_eq!(mail.to(TO).expect("a mail").subject(), subject, "{saved:?}");
        let Some(saved) = saved else { continue };
        let mail = OwnedMail {
            locale: saved.to_owned(),
        };
        assert_eq!(mail.to(TO).expect("a mail").subject(), subject, "{saved}");
    }
}

#[tokio::test]
async fn a_mail_naming_no_reader_is_written_in_the_apps_default_whatever_its_senders() {
    let _app = TestApp::for_module::<MailsModule>().await.expect("boots");
    let mail = InvoiceMail {
        day: date(chrono::NaiveDate::from_ymd_opt(2026, 12, 28).expect("a day")),
        total: number(1234.5).decimals(2),
    };
    let written = in_locale(locale("fr"), || mail.to(TO)).expect("a mail");
    assert_eq!(written.text(), "Due by December 28, 2026, 1,234.50 EUR");
}

#[tokio::test]
async fn a_mail_is_said_in_its_readers_language_whatever_its_senders() {
    let _app = TestApp::for_module::<MailsModule>().await.expect("boots");
    for (reader, subject, said) in [
        (
            Some("fr"),
            "Bienvenue Ada & <b>, vos 2 commandes",
            "Bonjour Ada & <b>, inscrite le 28 décembre 2026.\n\nL’équipe Acme",
        ),
        (
            // It has no page of its own, nor a subject.
            Some("fr-CA"),
            "Bienvenue Ada & <b>, vos 2 commandes",
            "Bonjour Ada & <b>, inscrite le 28 décembre 2026.\n\nL’équipe Acme",
        ),
        (
            Some("pl"),
            "Witaj Ada & <b>, 2 zamówienia",
            "Witaj Ada & <b>, od 28 grudnia 2026.\n\nThe Acme team",
        ),
        (
            None,
            "Welcome Ada & <b>, your 2 orders",
            "Hello Ada & <b>, since December 28, 2026.\n\nThe Acme team",
        ),
    ] {
        let mail = in_locale(locale("pl"), || welcome(reader));
        assert_eq!((mail.subject(), mail.text()), (subject, said), "{reader:?}");
        let html = mail.html().expect("a page");
        assert!(html.contains("Ada &amp; &lt;b&gt;"), "{html}");
        assert!(mail.attachments().is_empty());
    }
}

#[tokio::test]
async fn a_text_is_said_in_its_readers_language_and_reveals_a_secret_there_alone() {
    let _app = TestApp::for_module::<MailsModule>().await.expect("boots");
    let mail = CodeMail {
        locale: locale("fr"),
        code: "4242".to_owned().into(),
    };
    let mail = mail.to(TO).expect("a mail");
    assert_eq!((mail.subject(), mail.text()), ("Votre code", "Tapez 4242."));
}
