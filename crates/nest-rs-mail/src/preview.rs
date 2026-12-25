//! A mail on a page a browser shows: as its reader sees it on a computer and on a telephone, in
//! its words, and with its files. Nothing the mail holds runs there.

use std::io;
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

use crate::folder::MailFolder;
use crate::page::escape;
use crate::{MailAttachment, MailMessage, Mailbox, plain};

/// What opens each page. It shows images and styles, and runs nothing, whatever is on it.
const HEAD: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
    <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
    img-src data: https: http:; style-src 'unsafe-inline'\">\n<style>\n\
    body { margin: 24px; font: 14px/1.5 system-ui, sans-serif; color: #18181b; }\n\
    h1 { font-size: 20px; } h2 { font-size: 16px; }\n\
    dl { display: grid; grid-template-columns: max-content auto; gap: 0 16px; }\n\
    dt { color: #71717a; } dd { margin: 0; }\n\
    td, th { padding: 4px 16px 4px 0; text-align: left; }\n\
    iframe { border: 1px solid #d4d4d8; }\n\
    pre { white-space: pre-wrap; }\n\
    </style>\n";

/// What has a page read itself again, every two seconds.
const AGAIN: &str = "<meta http-equiv=\"refresh\" content=\"2\">\n";

/// The screens a mail is drawn on, by their width in pixels: a computer's, and a telephone's.
const SCREENS: [u32; 2] = [700, 375];

/// The most of a mail's HTML Gmail shows, in KB: the rest stands behind a link.
const GMAIL: usize = 102;

/// What opens each row of the list.
pub(crate) const ROW: &str = "<tr id=\"";

/// What a mail kept in a folder says beside what it holds.
pub(crate) struct Sent<'a> {
    /// What its files are named by.
    pub(crate) name: &'a str,
    pub(crate) from: &'a Mailbox,
    pub(crate) date: &'a str,
}

/// Draw `mail` in the target folder of the test running, as `mail/WelcomeMail.html`, or
/// `mail/WelcomeMail.fr.html` where its HTML says its language, and answer where.
pub fn preview(mail: &MailMessage) -> io::Result<PathBuf> {
    let folder = MailFolder::built_in().unwrap_or(MailFolder("target/mail".into()));
    let name = match mail.html().and_then(plain::language) {
        Some(language) => format!("{}.{language}.html", mail.name()),
        None => format!("{}.html", mail.name()),
    };
    folder.turn()?.write(&name, page(mail, None).as_bytes())
}

/// The page of `mail`, one `sent` or one a test draws, which reads itself again.
pub(crate) fn page(mail: &MailMessage, sent: Option<&Sent<'_>>) -> String {
    let subject = escaped(mail.subject());
    let again = if sent.is_none() { AGAIN } else { "" };
    let mut page = format!(
        "{HEAD}{again}<title>{subject}</title>\n</head>\n<body>\n<h1>{subject}</h1>\n<dl>\n"
    );
    let from = sent.map(|sent| sent.from).or(mail.from());
    let said = [
        (
            "From",
            all(from.map(std::slice::from_ref).unwrap_or_default()),
        ),
        ("To", all(mail.to())),
        ("Cc", all(mail.cc())),
        ("Bcc", all(mail.bcc())),
        ("Reply-To", all(mail.reply_to())),
        (
            "Date",
            sent.map(|sent| sent.date.to_owned()).unwrap_or_default(),
        ),
    ];
    let said = said.iter().map(|(name, said)| (*name, said.as_str()));
    for (name, said) in said
        .chain(mail.headers())
        .filter(|(_, said)| !said.is_empty())
    {
        page += &format!("<dt>{}</dt><dd>{}</dd>\n", escaped(name), escaped(said));
    }
    page += "</dl>\n";
    if let Some(sent) = sent {
        page += &format!(
            "<p><a href=\"{}.eml\">Open it in a mail client</a></p>\n",
            sent.name
        );
    }
    if let Some(html) = mail.html() {
        let weight = html.len().div_ceil(1024);
        if weight > GMAIL {
            page += &format!(
                "<p>Its HTML weighs {weight} KB: Gmail shows {GMAIL}, and the rest behind a \
                 link.</p>\n"
            );
        }
        // Followed in a page of its own, no link of the mail leaves its frame empty.
        let mut shown = html.replacen("<head>", "<head><base target=\"_blank\">", 1);
        for image in mail.images() {
            let named = format!("cid:{}", image.content_id().unwrap_or_default());
            shown = shown.replace(&named, &data(image).unwrap_or_default());
        }
        let shown = escaped(&shown);
        for width in SCREENS {
            page += &format!(
                "<iframe title=\"{width} pixels wide\" width=\"{width}\" height=\"800\" \
                 sandbox=\"allow-popups allow-popups-to-escape-sandbox\" \
                 srcdoc=\"{shown}\"></iframe>\n"
            );
        }
    }
    page += &format!("<h2>Its text</h2>\n<pre>{}</pre>\n", escaped(mail.text()));
    let unread = mail.images().iter().filter(|it| it.content().is_none());
    for file in mail.attachments().iter().chain(unread) {
        let name = escaped(file.name());
        page += &match data(file) {
            Some(data) => {
                let data = escaped(&data);
                format!("<p><a download=\"{name}\" href=\"{data}\">{name}</a></p>\n")
            }
            None => format!("<p>{name}, read from the storage as the mail leaves</p>\n"),
        };
    }
    page + "</body>\n</html>\n"
}

/// The line of the list `mail` is, `sent`.
pub(crate) fn row(mail: &MailMessage, sent: &Sent<'_>) -> String {
    let (name, subject, to) = (sent.name, escaped(mail.subject()), escaped(&all(mail.to())));
    format!(
        "{ROW}{name}\"><td><a href=\"{name}.html\">{subject}</a></td><td>{to}</td><td>{}</td>\
         <td>{}</td></tr>",
        mail.name(),
        escaped(sent.date),
    )
}

/// The list of the mails kept, `rows` being one each, the last one first.
pub(crate) fn list(rows: &[&str]) -> String {
    format!(
        "{HEAD}{AGAIN}<title>Mails</title>\n</head>\n<body>\n<h1>Mails</h1>\n<table>\n\
         <tr><th>Subject</th><th>To</th><th>Mail</th><th>Date</th></tr>\n{}\n</table>\n\
         </body>\n</html>\n",
        rows.join("\n")
    )
}

fn all(mailboxes: &[Mailbox]) -> String {
    let named = mailboxes.iter().map(|named| named.header().to_string());
    named.collect::<Vec<_>>().join(", ")
}

/// What `file` holds as an address of its own, where it is read already.
fn data(file: &MailAttachment) -> Option<String> {
    let content = BASE64.encode(file.content()?);
    Some(format!("data:{};base64,{content}", file.content_type()))
}

fn escaped(words: &str) -> String {
    let mut said = String::with_capacity(words.len());
    escape(words, &mut said);
    said
}
