//! The rules a mail's declaration follows: the runtime's copies, pinned against
//! those `#[mail]` checks a struct's name, its subject and its text with, since the
//! macro crate cannot depend on this one.

use nest_rs_codegen::__private::{
    invalid_mail_line, invalid_mail_name, invalid_mail_text, is_valid_mail_line,
    is_valid_mail_name, is_valid_mail_text, mail_header_refusal, mail_image,
};
use nest_rs_config::{Config as _, ConfigService};
use nest_rs_mail::__private::{MailPage, MailParts, NAME_MAX, addressed};
use nest_rs_mail::{MailAttachment, MailConfig};

#[test]
fn the_decorator_s_copy_of_the_name_rule_agrees_with_the_one_a_mail_is_read_by() {
    let longest = "é".repeat(NAME_MAX);
    let too_long = "a".repeat(NAME_MAX + 1);
    for name in [
        "WelcomeMail",
        "Réinitialisation_2",
        "_",
        longest.as_str(),
        "",
        "Welcome Mail",
        "a\nb",
        "a-b",
        "\u{938}\u{94d}\u{935}Mail",
        "Order\u{b7}Mail",
        too_long.as_str(),
    ] {
        let read = addressed(name, "ada@acme.test", MailParts::default());
        assert_eq!(is_valid_mail_name(name), read.is_ok(), "{name:?}");
        if let Err(refused) = read {
            let said = refused.to_string();
            assert_eq!(invalid_mail_name(), format!("#[mail]: {said}"), "{name:?}");
            assert!(said.contains(&format!("1 to {NAME_MAX}")), "{said}");
        }
    }
}

#[test]
fn the_decorator_s_copies_of_a_line_s_and_a_text_s_rules_agree_with_those_a_mail_is_read_by() {
    let beyond = ['\u{200b}', '\u{2028}', '\u{2029}', '\u{feff}', '中'];
    for c in ('\0'..='\u{ff}').chain(beyond) {
        let words = format!("a{c}b");
        let subject = MailParts {
            subject: words.clone(),
            ..MailParts::default()
        };
        let headers = MailParts {
            headers: vec![("X-Order", words.clone())],
            ..MailParts::default()
        };
        for (key, parts) in [("subject", subject), ("headers", headers)] {
            let read = addressed("WelcomeMail", "ada@acme.test", parts);
            assert_eq!(is_valid_mail_line(&words), read.is_ok(), "{key}: {words:?}");
            if let Err(said) = read {
                assert_eq!(invalid_mail_line(key), format!("#[mail] `{key}`: {said}"));
            }
        }
        let text = MailParts {
            text: words.clone(),
            ..MailParts::default()
        };
        let read = addressed("WelcomeMail", "ada@acme.test", text);
        assert_eq!(is_valid_mail_text(&words), read.is_ok(), "{words:?}");
        if let Err(said) = read {
            assert_eq!(invalid_mail_text(), format!("#[mail] `text`: {said}"));
        }
    }
}

#[test]
fn the_decorator_s_copy_of_what_an_image_is_agrees_with_the_one_a_mail_is_read_by() {
    for content in [
        &b"\x89PNG"[..],
        b"\xff\xd8\xff",
        b"GIF89a",
        b"GIMP",
        b"",
        b"RIFF0000WEBP",
        b"RIFF0000WAVE",
        b"<svg/>",
        b"BM",
    ] {
        let mut page = MailPage::default();
        page.image("image", &MailAttachment::new("image", content));
        let parts = MailParts {
            html: Some(page),
            ..MailParts::default()
        };
        let read = addressed("WelcomeMail", "ada@acme.test", parts);
        let read = read.map(|mail| mail.images()[0].content_type().to_owned());
        let expected = mail_image(content).map(str::to_owned);
        let expected = expected.map_err(|why| format!("the mail's image {why}"));
        assert_eq!(read.map_err(|refused| refused.to_string()), expected);
    }
}

#[test]
fn a_header_no_declaration_adds_is_one_no_deployment_adds() {
    let longest = "a".repeat(76);
    let too_long = "a".repeat(77);
    for name in [
        "X-Entity-Ref-ID",
        "Auto-Submitted",
        "Keywords",
        longest.as_str(),
        "",
        "X Order",
        "X-Order:",
        "X_Order",
        "X-Ordér",
        too_long.as_str(),
        "BCC",
        "Cc",
        "Content-Type",
        "content-",
        "Date",
        "DKIM-Signature",
        "From",
        "In-Reply-To",
        "List-Unsubscribe",
        "List-Unsubscribe-Post",
        "Message-ID",
        "MIME-Version",
        "Received",
        "References",
        "Reply-To",
        "Return-Path",
        "Sender",
        "Subject",
        "To",
    ] {
        let set = serde_json::json!({ name: "x" }).to_string();
        let set = [("FROM", "a@acme.test"), ("HEADERS", set.as_str())];
        let env = ConfigService::with_vars("mail", set);
        let read = MailConfig::from_env(&env, MailConfig::default());
        let refusal = mail_header_refusal(name);
        assert_eq!(refusal.is_none(), read.is_ok(), "{name:?}");
        if let (Some(refusal), Err(refused)) = (refusal, read) {
            let why = refusal
                .strip_prefix("#[mail] `headers`: ")
                .expect("the site leads");
            assert!(refused.to_string().ends_with(why), "{refused} / {refusal}");
        }
    }
}
