//! What a `file:///` URL keeps: a folder read back as a mail client and a browser read it.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use html5gum::{Token, Tokenizer};
use nest_rs_config::var_name;
use nest_rs_mail::{MailAttachment, MailConfig, MailModule, Mailbox, Mailer, mail};
use nest_rs_testing::{HeadlessApp, LogCapture, printed};
use url::Url;

use crate::redirect::to_qa;
use crate::sending;

const SCRIPT: &str = "<script>document.title = 'ran'</script>";

#[mail(subject = "Kept {number} {value}", html, headers("X-Value" = "{value}"))]
struct KeptMail {
    number: usize,
    value: &'static str,
    report: MailAttachment,
}

async fn keeping(folder: &Path) -> (HeadlessApp, Arc<Mailer>) {
    let booted = boot(folder, sending()).await;
    booted.unwrap_or_else(|refused| panic!("a folder boots with no server: {refused:#}"))
}

async fn boot(folder: &Path, config: MailConfig) -> anyhow::Result<(HeadlessApp, Arc<Mailer>)> {
    let url = Url::from_file_path(folder).expect("a whole path");
    let app = HeadlessApp::builder()
        .provide(MailConfig {
            url: url.into(),
            ..config
        })
        .module::<MailModule>()
        .build_headless()
        .await?;
    let mailer = app.container().get::<Mailer>().expect("provided");
    Ok((app, mailer))
}

async fn kept(mailer: &Mailer, number: usize) {
    let mail = KeptMail {
        number,
        value: SCRIPT,
        report: MailAttachment::new("a\"b.pdf", "%PDF"),
    };
    let ada = Mailbox::new(SCRIPT, "ada@acme.test").expect("an address");
    let mail = mail.to(ada).expect("a mail");
    let receipt = mailer.send(mail).await.expect("kept");
    assert_eq!(receipt.backend_id(), None);
}

/// The files of `folder` ending with `kind`, by their names.
fn files(folder: &Path, kind: &str) -> Vec<String> {
    let files = fs::read_dir(folder).expect("a folder").flatten();
    let files = files.map(|file| file.file_name().into_string().expect("a name"));
    files.filter(|name| name.ends_with(kind)).collect()
}

/// What each `tag` of `page` says in its attribute `name`.
fn said(page: &str, tag: &str, name: &str) -> Vec<String> {
    let tags = Tokenizer::new(page)
        .flatten()
        .filter_map(|token| match token {
            Token::StartTag(found) if *found.name == tag.as_bytes() => Some(found),
            _ => None,
        });
    let said = tags.filter_map(|tag| tag.attributes.get(name.as_bytes()).cloned());
    said.map(|it| String::from_utf8_lossy(&it).into_owned())
        .collect()
}

#[tokio::test]
async fn a_mail_is_kept_as_its_server_reads_it_and_on_a_page_that_runs_nothing() {
    let logs = LogCapture::install();
    let held = tempfile::tempdir().expect("a folder");
    let folder = held.path().join("mail");
    let (_app, mailer) = keeping(&folder).await;
    let line = logs.expect_one(
        nest_rs_mail::TARGET,
        "every mail is kept in a folder, and none is sent",
    );
    let list = folder.join("mails.html");
    assert_eq!(line.field("list"), Some(list.display().to_string()));
    mailer.check().await.expect("a folder to keep them in");
    // Opened before its first mail, it shows it as it comes.
    assert!(list.is_file());
    kept(&mailer, 1).await;
    let line = logs.expect_one(nest_rs_mail::TARGET, "mail sent");
    assert_eq!(line.field("backend_id"), None);

    let [eml] = &files(&folder, ".eml")[..] else {
        panic!("one mail");
    };
    let written = fs::read_to_string(folder.join(eml)).expect("kept");
    assert!(
        written.contains("\r\nContent-Type: multipart/mixed;"),
        "{written}"
    );
    let page = fs::read_to_string(folder.join(eml.replace(".eml", ".html"))).expect("drawn");
    let listed = fs::read_to_string(&list).expect("listed");
    assert_eq!(said(&listed, "a", "href"), [eml.replace(".eml", ".html")]);
    assert_eq!(said(&page, "a", "href")[0], *eml);
    for page in [&page, &listed] {
        // Its subject says it too.
        assert!(!page.contains("<script"), "{page}");
        let policy = &said(page, "meta", "content")[0];
        assert!(policy.starts_with("default-src 'none'; "), "{policy}");
        assert!(!policy.contains("script"), "{policy}");
    }
    let frames = said(&page, "iframe", "sandbox");
    assert_eq!(frames, ["allow-popups allow-popups-to-escape-sandbox"; 2]);
    let shown = &said(&page, "iframe", "srcdoc")[0];
    assert!(shown.contains(SCRIPT), "the mail as its reader is sent it");
    let image = &said(shown, "img", "src")[0];
    assert!(image.starts_with("data:image/gif;base64,R0lG"), "{image}");
    assert_eq!(said(&page, "a", "download"), ["a\"b.pdf"]);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| fs::metadata(path).expect("there").permissions().mode() & 0o777;
        assert_eq!(mode(&folder), 0o700);
        for name in files(&folder, "") {
            assert_eq!(mode(&folder.join(&name)), 0o600, "{name}");
        }
    }
}

#[tokio::test]
async fn a_folder_no_mail_can_be_kept_in_is_named_at_boot_and_by_each_send() {
    let held = tempfile::tempdir().expect("a folder");
    let folder = held.path().join("mail");
    let (_app, mailer) = keeping(&folder).await;
    fs::remove_dir_all(&folder).expect("removed");
    fs::write(&folder, "a file").expect("in its place");

    let mail = NoteMail.to("ada@acme.test").expect("a mail");
    let refused = mailer.send(mail).await.expect_err("nowhere to keep it");
    let named = format!("`{}`", folder.display());
    let said = printed(&refused);
    assert!(said.contains(&named), "{said}");

    let Err(refused) = boot(&folder, sending()).await else {
        panic!("the boot is refused");
    };
    let said = format!("{refused:#}");
    for part in [named, var_name("mail", "URL")] {
        assert!(said.contains(&part), "{said}");
    }
}

#[mail(subject = "Note", text = "Noted.")]
struct NoteMail;

#[tokio::test]
async fn a_mail_going_to_one_address_is_drawn_as_it_is_written() {
    let held = tempfile::tempdir().expect("a folder");
    let config = MailConfig {
        redirect_to: to_qa(),
        ..sending()
    };
    let (_app, mailer) = boot(held.path(), config).await.expect("boots");
    let mail = NoteMail.to("ada@acme.test").expect("a mail");
    mailer.send(mail).await.expect("kept");
    let pages = files(held.path(), "");
    let pages: Vec<_> = pages.iter().filter(|it| !it.starts_with('.')).collect();
    assert_eq!(pages.len(), 3, "{pages:?}");
    for page in pages {
        let page = fs::read_to_string(held.path().join(page)).expect("kept");
        assert!(page.contains("ada@acme.test"), "{page}");
        assert!(!page.contains("qa@acme.test"), "{page}");
    }
}

#[tokio::test]
async fn the_processes_of_an_app_keep_their_mails_in_one_folder() {
    let held = tempfile::tempdir().expect("a folder");
    let ((_api, api), (_worker, worker)) = tokio::join!(keeping(held.path()), keeping(held.path()));
    let all = |mailer: Arc<Mailer>| async move {
        for number in 0..10 {
            kept(&mailer, number).await;
        }
    };
    tokio::join!(all(api), all(worker));
    let listed = fs::read_to_string(held.path().join("mails.html")).expect("listed");
    assert_eq!(said(&listed, "a", "href").len(), 20);
    assert_eq!(files(held.path(), ".eml").len(), 20);
}
