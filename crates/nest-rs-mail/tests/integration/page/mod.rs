//! A mail written in HTML: what its template says of each value, read back by the tokenizer
//! of the HTML standard.

use std::borrow::Cow;
use std::sync::Arc;

use html5gum::{Token, Tokenizer};
use nest_rs_core::Secret;
use nest_rs_mail::{MailAttachment, MailMessage, mail};

const TO: &str = "ada@acme.test";

fn html(mail: &MailMessage) -> &str {
    mail.html().expect("written in HTML")
}

#[mail(subject = "Places", html)]
struct PlacesMail<'a> {
    value: &'a str,
}

/// Each tag of `page` with the attributes it holds, then each value and each run of words.
fn read(page: &str) -> (String, Vec<String>) {
    let (mut tags, mut said) = (String::new(), Vec::new());
    for token in Tokenizer::new(page).flatten() {
        match token {
            Token::StartTag(tag) => {
                tags += &String::from_utf8_lossy(&tag.name);
                for (name, value) in &tag.attributes {
                    tags += &format!(" {}", String::from_utf8_lossy(name));
                    said.push(String::from_utf8_lossy(value).into_owned());
                }
                tags.push('>');
            }
            Token::EndTag(tag) => tags += &format!("/{}>", String::from_utf8_lossy(&tag.name)),
            Token::String(words) => said.push(String::from_utf8_lossy(&words).into_owned()),
            Token::Comment(comment) => tags += &format!("!{}>", String::from_utf8_lossy(&comment)),
            Token::Error(error) => panic!("{error:?}: {page}"),
            _ => {}
        }
    }
    (tags, said)
}

/// OWASP's cross-site scripting cheat sheets, one of each kind.
#[test]
fn whatever_a_value_holds_it_is_words_where_it_stands() {
    let plain = PlacesMail { value: "plain" }.to(TO).expect("a mail");
    let (tags, _) = read(html(&plain));
    for value in [
        "<script>alert(1)</script>",
        "\"><script>alert(1)</script>",
        "'><img src=x onerror=alert(1)>",
        "\" onerror=\"alert(1)",
        "' onmouseover='alert(1)",
        "` onmouseover=alert(1) `",
        "</title></style></pre></td></table><script>alert(1)</script>",
        "<svg/onload=alert(1)>",
        "<!--",
        "--><script>alert(1)</script>",
        "<![endif]--><script>alert(1)</script>",
        "&lt;script&gt;alert(1)&lt;/script&gt;",
        "&#60;script&#62; &quot;&#34",
        "%22%3E%3Cscript%3Ealert(1)",
        "javascript:alert(1)",
        "a@evil.test?cc=b@evil.test&body=c",
        "../../evil?x=1&y=2#z",
        "\u{ff1c}script\u{ff1e} \u{2028} \u{202e}",
        "{{ value }} {% if value %} {# value #}",
    ] {
        let mail = PlacesMail { value }.to(TO).expect(value);
        let (read, said) = read(html(&mail));
        assert_eq!(read, tags, "{value}: no tag and no attribute of its own");
        let whole = said.iter().filter(|said| said.contains(value)).count();
        assert_eq!(whole, 10, "{value}: whole wherever it is words: {said:?}");
        let addresses = said.iter().filter(|said| said.starts_with("https://"));
        for address in addresses {
            let url = url::Url::parse(address).expect("an address");
            assert_eq!(url.host_str(), Some("acme.test"), "{value}");
            assert!(
                url.path_segments().expect("a path").count() < 4,
                "{address}"
            );
            assert!(url.query_pairs().count() < 3, "{address}");
        }
        let written = said
            .iter()
            .find(|said| said.starts_with("mailto:"))
            .expect("a mailto");
        assert!(!written.contains(['?', '&']), "{written}");
        assert!(mail.text().contains(value), "{value}: {}", mail.text());
    }
}

#[mail(subject = "Link", html)]
struct LinkMail<'a> {
    url: &'a str,
    to: &'a str,
    about: &'a str,
}

fn linking(url: &str) -> Result<MailMessage, String> {
    let mail = LinkMail {
        url,
        to: "ada+news@acme.test",
        about: "Your news & mine",
    };
    mail.to(TO).map_err(|refused| refused.to_string())
}

#[test]
fn a_link_goes_where_a_reader_may_follow_it() {
    for (url, written) in [
        (
            "https://acme.test/a?b=1&c=\"2\"",
            "https://acme.test/a?b=1&c=%222%22",
        ),
        ("HTTP://acme.test", "http://acme.test/"),
        (
            "mailto:ada@acme.test?subject=Hi",
            "mailto:ada@acme.test?subject=Hi",
        ),
        ("tel:+33123", "tel:+33123"),
        // Read as a browser reads it, and written so.
        (
            "https://acme.test\\@evil.test",
            "https://acme.test/@evil.test",
        ),
    ] {
        let mail = linking(url).expect(url);
        assert_eq!(mail.link("Follow it").as_deref(), Some(written));
        assert_eq!(
            mail.link("us").as_deref(),
            Some("mailto:ada+news@acme.test?subject=Your%20news%20%26%20mine"),
            "a value inside an address is one part of it"
        );
    }
    for url in [
        "javascript:marked",
        " JaVaScRiPt:marked",
        "java\tscript:marked",
        "\u{1}javascript:marked",
        "data:text/html,marked",
        "vbscript:marked",
        "file:///marked",
        "//marked.test",
        "/marked",
        "marked.test",
        "https://",
        "",
    ] {
        let refused = linking(url).expect_err(url);
        assert_eq!(
            refused,
            "the mail's address at link.html:2 is no `https`, `http`, `mailto` or `tel` one"
        );
    }
}

struct Post<'a> {
    title: Cow<'a, str>,
    place: (u32, f64),
    is_read: bool,
    excerpt: Option<Arc<String>>,
    tags: Vec<&'a str>,
}

#[mail(subject = "Your week", html)]
struct DigestMail<'a> {
    name: &'a str,
    note: Option<Cow<'a, str>>,
    score: f64,
    posts: Arc<[Post<'a>]>,
}

#[test]
fn a_template_shows_what_its_values_ask() {
    let post = |title: &'static str, rank, is_read| Post {
        title: title.into(),
        place: (rank, f64::from(rank) / 3.0),
        is_read,
        excerpt: Some(Arc::new(format!("On {title}."))),
        tags: if is_read {
            vec!["one", "two"]
        } else {
            Vec::new()
        },
    };
    let written = |note: Option<&'static str>, posts: Vec<Post<'static>>| {
        let mail = DigestMail {
            name: "Ada",
            note: note.map(Into::into),
            score: 1.5,
            posts: posts.into(),
        };
        mail.to(TO).expect("a mail").text().to_owned()
    };
    let posts = vec![
        post("Tea", 1, true),
        post("Cups", 2, false),
        post("Milk", 3, false),
    ];
    assert_eq!(
        written(Some("Hello"), posts),
        "Your week, Ada\n\nHello\n\n123\n\n1. Tea, first, 0.3\n\nOn Tea.\n\none, two\n\n\
         2. Cups, 0.7\n\nno tag\n\n3. Milk, new, 1.0\n\nno tag\n\nWritten for Ada."
    );
    assert_eq!(
        written(None, vec![post("Cups", 2, false)]),
        "Your week, Ada\n\nNo note.\n\n1\n\n1. Cups, new, 0.7\n\nno tag\n\nWritten for Ada."
    );
    assert_eq!(
        written(None, Vec::new()),
        "Your week, Ada\n\nNobody wrote, Ada."
    );
}

#[mail(
    subject("en" = "Welcome, {name}", "fr" = "Bienvenue, {name}"),
    html
)]
struct WelcomeMail<'a> {
    language: Option<&'a str>,
    name: &'a str,
}

#[mail(
    subject("en" = "Your code", "fr" = "Votre code"),
    text("FR" = "Votre code : {code}", "en" = "Your code: {code}")
)]
struct CodeMail {
    language: String,
    code: u32,
}

#[mail(subject("en" = "One"), text("en" = "One"))]
struct OneMail {
    language: Option<String>,
}

#[test]
fn a_mail_is_written_in_the_language_of_its_reader() {
    for (language, subject, said) in [
        (
            Some("fr"),
            "Bienvenue, Ada",
            "Bonjour Ada, votre compte est prêt.\n\nL’équipe Acme",
        ),
        (
            Some("fr_CA"),
            "Bienvenue, Ada",
            "Bonjour Ada, votre compte est prêt.\n\nL’équipe Acme",
        ),
        (
            Some("de"),
            "Welcome, Ada",
            "Hello Ada, your account is ready.\n\nThe Acme team",
        ),
        (
            None,
            "Welcome, Ada",
            "Hello Ada, your account is ready.\n\nThe Acme team",
        ),
    ] {
        let mail = WelcomeMail {
            language,
            name: "Ada",
        }
        .to(TO)
        .expect("a mail");
        assert_eq!(
            (mail.subject(), mail.text()),
            (subject, said),
            "{language:?}"
        );
        // Each is drawn for a browser on a page of its own.
        let read = if subject.starts_with('B') { "fr" } else { "en" };
        let page = nest_rs_mail::__private::preview(&mail).expect("drawn");
        assert!(
            page.ends_with(format!("mail/WelcomeMail.{read}.html")),
            "{page:?}"
        );
    }
    // Its reader's, though it is written in one so far.
    let language = Some("fr".to_owned());
    let one = OneMail { language }.to(TO).expect("a mail");
    assert_eq!((one.text(), one.attachments().len()), ("One", 0));
    for (language, said) in [("fr", "Votre code : 42"), ("en-GB", "Your code: 42")] {
        let language = language.to_owned();
        let mail = CodeMail { language, code: 42 }.to(TO).expect("a mail");
        assert_eq!(mail.text(), said);
    }
}

#[mail(subject = "Your ticket", html)]
struct TicketMail {
    code: Option<MailAttachment>,
    map: &'static str,
    ticket: MailAttachment,
}

#[test]
fn an_image_a_template_shows_goes_with_the_mail_and_not_among_its_files() {
    let written = |code: Option<MailAttachment>, map| {
        let ticket = MailAttachment::new("ticket.pdf", "%PDF");
        TicketMail { code, map, ticket }.to(TO)
    };
    let names = |files: &[MailAttachment]| -> Vec<String> {
        files.iter().map(|file| file.name().to_owned()).collect()
    };
    let code = MailAttachment::new("code", b"GIF89a a code");
    let mail = written(Some(code), "https://acme.test/map.webp").expect("a mail");
    assert_eq!(names(mail.attachments()), ["ticket.pdf"]);
    assert_eq!(names(mail.images()), ["dot.gif", "code"], "each once");
    assert_eq!(
        mail.images()[1].content(),
        Some(b"GIF89a a code".as_slice())
    );
    assert_eq!(mail.images()[1].content_type(), "image/gif");
    assert_eq!(
        mail.text(),
        "Acme\n\nShow this code at the door.\n\nYour code The way there"
    );
    let (_, said) = read(html(&mail));
    let shown: Vec<&String> = said
        .iter()
        .filter(|it| it.starts_with("cid:") || it.starts_with("https:"))
        .collect();
    let [logo, code, map, dot] = shown[..] else {
        panic!("four images: {said:?}");
    };
    assert_eq!((logo, map.as_str()), (dot, "https://acme.test/map.webp"));
    let named = mail.images().iter().filter_map(MailAttachment::content_id);
    let named: Vec<String> = named.map(|id| format!("cid:{id}")).collect();
    assert_eq!([logo, code], [&named[0], &named[1]], "each by its own name");
    assert_ne!(logo, code);
    assert_eq!(mail.attachments()[0].content_id(), None);
    let stored = MailAttachment::stored("code.png", "codes/1");
    let mail = written(Some(stored), "https://acme.test/map.webp").expect("a mail");
    let page = nest_rs_mail::__private::preview(&mail).expect("drawn");
    let page = std::fs::read_to_string(page).expect("a page");
    let said = "<p>code.png, read from the storage as the mail leaves</p>";
    assert!(page.contains(said), "{page}");
    assert!(!page.contains("<p>dot.gif, read"), "{page}");
    let again = written(None, "https://acme.test/map.webp").expect("a mail");
    assert_eq!(names(again.images()), ["dot.gif"]);
    assert!(
        html(&again).contains(logo.as_str()),
        "named by what it holds"
    );

    let refused = |code: MailAttachment, map| {
        let refused = written(Some(code), map).expect_err("no image");
        refused.to_string()
    };
    assert_eq!(
        refused(
            MailAttachment::new("code.png", "RIFF0000WEBPmarked"),
            "https://acme.test"
        ),
        "the mail's address at ticket.html:3 leads to a WebP: every client shows a PNG, a JPEG \
         or a GIF alone"
    );
    assert_eq!(
        refused(
            MailAttachment::stored("code.webp", "marked"),
            "https://acme.test"
        ),
        "the mail's address at ticket.html:3 leads to a stored file whose type is no PNG, JPEG \
         or GIF, which every client shows"
    );
    for address in [
        "javascript:marked",
        "data:image/png;base64,marked",
        "cid:marked",
        "https:///marked",
        "//marked.test/x.png",
        "marked.png",
    ] {
        assert_eq!(
            refused(MailAttachment::stored("code.JPG", "codes/1"), address),
            "the mail's address at ticket.html:4 is no `https`, `http`, `mailto` or `tel` one",
            "{address}"
        );
    }
}

#[mail(subject = "Exported", html)]
struct ExportedMail {
    name: &'static str,
}

#[test]
fn a_page_another_engine_wrote_leaves_as_it_stands() {
    let mail = ExportedMail { name: "<b>" }.to(TO).expect("a mail");
    let template = include_str!("exported.html");
    assert_eq!(html(&mail), template.replace("{{ name }}", "&lt;b&gt;"));
    assert_eq!(mail.text(), "<b>");
}

#[mail(subject = "Rendered", html)]
struct RenderedMail<'a> {
    page: &'a str,
}

/// A page as MJML renders it.
const RENDERED: &str = r#"<!doctype html><html lang="en"><head><title>Launch</title>
<!--[if !mso]><!--><meta http-equiv="X-UA-Compatible" content="IE=edge"><!--<![endif]-->
<style type="text/css">@media only screen and (min-width:480px) { .half { width:50% !important; } }</style></head>
<body><div style="display:none;max-height:0px;">A first look</div>
<!--[if mso | IE]><table role="presentation"><tr><td style="width:300px;"><![endif]-->
<div class="half"><p>Big news &amp; more.</p><a href="https://acme.test/launch">Read it</a></div>
<!--[if mso | IE]></td></tr></table><![endif]--></body></html>"#;

#[test]
fn a_page_the_app_made_leaves_as_it_stands() {
    let page = RENDERED.trim_start_matches("<!doctype html>");
    let mail = RenderedMail { page }.to(TO).expect("a mail");
    assert_eq!(html(&mail), format!("{RENDERED}\n"));
    assert_eq!(
        mail.text(),
        "Big news & more.\n\nRead it <https://acme.test/launch>"
    );
    let own = RenderedMail { page: RENDERED }.to(TO).expect("a mail");
    assert_eq!(html(&own), format!("<!doctype html>{RENDERED}\n"));
}

#[mail(subject = "Reset your password", html, secrets(link))]
struct ResetMail {
    link: Secret<String>,
}

#[mail(subject = "By hand", html, text = "By hand: {link}", secrets(link))]
struct ByHandMail {
    link: Secret<String>,
}

#[test]
fn the_text_is_read_off_the_html_unless_it_is_written_by_hand() {
    let link = || Secret::from("https://acme.test/reset/s3cr3t".to_owned());
    let mail = ResetMail { link: link() }.to(TO).expect("a mail");
    assert_eq!(
        mail.text(),
        "Choose a new password <https://acme.test/reset/s3cr3t>"
    );
    assert!(!format!("{mail:?}").contains("s3cr3t"));
    let mail = ByHandMail { link: link() }.to(TO).expect("a mail");
    assert_eq!(mail.text(), "By hand: https://acme.test/reset/s3cr3t");
    assert!(html(&mail).contains(">In HTML: https://acme.test/reset/s3cr3t</p>"));
}

#[mail(subject = "Your page", html)]
struct HostMail<'a> {
    host: &'a str,
    slug: &'a str,
}

#[test]
fn a_host_left_out_makes_no_other_of_what_follows_it() {
    let linking = |host, slug| HostMail { host, slug }.to(TO);
    let mail = linking("acme.test", "evil.test").expect("a mail");
    assert_eq!(
        mail.link("Read it").as_deref(),
        Some("https://acme.test/evil.test")
    );
    let refused = linking("", "evil.test").expect_err("no host");
    assert_eq!(
        refused.to_string(),
        "the mail's address at host.html:1 is no `https`, `http`, `mailto` or `tel` one"
    );
}

#[mail(subject = "Your files", html)]
struct FilesMail {
    is_late: bool,
    pdf: Option<MailAttachment>,
    photos: Vec<MailAttachment>,
    names: Vec<&'static str>,
    /// Shown, by the name of a row.
    shots: Vec<MailAttachment>,
    /// Written nowhere: the template names a row `file`, and reads `loop.last`.
    file: MailAttachment,
    r#loop: MailAttachment,
}

#[test]
fn a_file_a_template_only_asks_about_is_carried() {
    let file = |name: &str| MailAttachment::new(name, b"GIF89a");
    let mail = FilesMail {
        is_late: true,
        pdf: Some(file("invoice.pdf")),
        photos: vec![file("one.png"), file("two.png")],
        names: vec!["one", "two"],
        shots: vec![file("shot.png")],
        file: file("terms.pdf"),
        r#loop: file("loop.pdf"),
    };
    let mail = mail.to(TO).expect("a mail");
    let carried = mail.attachments().iter().map(MailAttachment::name);
    assert_eq!(
        carried.collect::<Vec<_>>(),
        ["invoice.pdf", "one.png", "two.png", "terms.pdf", "loop.pdf"]
    );
    assert_eq!(mail.images()[0].name(), "shot.png");
    assert_eq!(
        mail.text(),
        "Hello, late.\n\nThe invoice is attached.\n\none, two"
    );
}
