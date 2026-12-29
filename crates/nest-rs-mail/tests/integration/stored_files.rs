use std::error::Error;
use std::future::{pending, ready};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nest_rs_core::async_trait;
use nest_rs_mail::__private::{MailPage, MailParts, StoredFiles, addressed};
use nest_rs_mail::{
    MailAttachment, MailConfig, MailDelivery, MailError, MailMessage, MailReceipt, MailRedirect,
    MailTransport, Mailer, TARGET, mail,
};
use nest_rs_testing::{HeadlessApp, LogCapture, printed};

use crate::redirect::{to_qa, under};
use crate::{over, sending};

const MIB: usize = 1024 * 1024;

#[mail(subject = "Your invoice", text = "It is due in thirty days.")]
struct InvoiceMail {
    files: Vec<MailAttachment>,
}

fn carrying(files: Vec<MailAttachment>) -> MailMessage {
    InvoiceMail { files }.to("ada@home.test").expect("a mail")
}

/// A transport keeping the files each mail carried.
#[derive(Default)]
struct Files(Mutex<Vec<Vec<MailAttachment>>>);

impl Files {
    fn taken(&self) -> Vec<Vec<MailAttachment>> {
        std::mem::take(&mut *self.0.lock().expect("lock"))
    }
}

#[async_trait]
impl MailTransport for Files {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
        let files = delivery.message().attachments().to_vec();
        self.0.lock().expect("lock").push(files);
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        Ok(())
    }
}

type Read = Result<Option<Vec<u8>>, Box<dyn Error + Send + Sync>>;

/// A storage answering a key, and the most asked of its file, as `0` does.
struct Storing<F>(F);

#[async_trait]
impl<F, A> StoredFiles for Storing<F>
where
    F: Fn(&str, usize) -> A + Send + Sync + 'static,
    A: Future<Output = Read> + Send + 'static,
{
    async fn read(&self, key: &str, most: usize) -> Read {
        (self.0)(key, most).await
    }
}

async fn lost() -> Read {
    panic!("the client lost its socket");
}

/// An app sending through `transport` as `config` says, its storage bound as `stored`.
async fn storing(
    transport: &Arc<Files>,
    config: MailConfig,
    stored: impl StoredFiles,
) -> (HeadlessApp, Arc<Mailer>) {
    let app = over(Arc::clone(transport) as _, config)
        .provide_dyn::<dyn StoredFiles>(Arc::new(stored))
        .build_headless()
        .await
        .expect("boots");
    let mailer = app.container().get().expect("provided");
    (app, mailer)
}

#[test]
fn a_stored_file_is_read_each_time_its_mail_leaves_whoever_it_goes_to() {
    under(Some("test"), async || {
        for redirect_to in [MailRedirect::Off, to_qa()] {
            let transport = Arc::new(Files::default());
            let config = MailConfig {
                redirect_to,
                ..sending()
            };
            let reads = AtomicUsize::new(0);
            let stored = Storing(move |key: &str, _| {
                let read = reads.fetch_add(1, Ordering::SeqCst);
                ready(Ok(Some(format!("{key}, read {read}").into_bytes())))
            });
            let (_app, mailer) = storing(&transport, config, stored).await;
            let mail = carrying(vec![
                MailAttachment::stored("invoice.pdf", "invoices/42"),
                MailAttachment::new("terms.txt", "terms"),
            ]);
            for content in ["invoices/42, read 0", "invoices/42, read 1"] {
                mailer.send(mail.clone()).await.expect("sent");
                let carried = transport.taken().pop().expect("a mail");
                let read = carried
                    .iter()
                    .map(|file| (file.name(), file.content_type(), file.content()));
                let invoice = ("invoice.pdf", "application/pdf", Some(content.as_bytes()));
                let terms = (
                    "terms.txt",
                    "text/plain; charset=utf-8",
                    Some(&b"terms"[..]),
                );
                assert_eq!(read.collect::<Vec<_>>(), [invoice, terms]);
            }
        }
    });
}

#[tokio::test]
async fn the_files_of_a_mail_are_bounded_together_wherever_they_are() {
    let transport = Arc::new(Files::default());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let stored = Storing({
        let asked = Arc::clone(&asked);
        move |_: &str, most| {
            asked.lock().expect("lock").push(most);
            ready(Ok(Some(vec![7; 20 * MIB])))
        }
    });
    let (_app, mailer) = storing(&transport, sending(), stored).await;
    let beside = |beside: usize| {
        carrying(vec![
            MailAttachment::new("a", vec![7; beside]),
            MailAttachment::stored("b", "large"),
        ])
    };
    mailer.send(beside(5 * MIB)).await.expect("25 MiB");
    assert_eq!(transport.taken().len(), 1);
    let mut page = MailPage::default();
    let image = [b"GIF89a".to_vec(), vec![7; 25 * MIB]].concat();
    page.image("image", &MailAttachment::new("map.gif", image));
    let parts = MailParts {
        html: Some(page),
        ..MailParts::default()
    };
    for past in [
        addressed("MapMail", "ada@home.test", parts).expect("a mail"),
        beside(5 * MIB + 1),
        carrying(vec![MailAttachment::new("a", vec![7; 25 * MIB + 1])]),
    ] {
        let refused = mailer.send(past).await.expect_err("past the bound");
        assert_eq!(
            refused.to_string(),
            "the mail's attachment brings its files past the 25 MiB a mail carries: write where \
             to download it instead"
        );
        assert!(refused.is_permanent());
    }
    assert!(transport.taken().is_empty());
    let asked = asked.lock().expect("lock").clone();
    assert_eq!(asked, [20 * MIB, 20 * MIB - 1], "what is left of the bound");
}

#[tokio::test]
async fn a_file_nothing_is_stored_of_fails_its_mail_for_good() {
    let transport = Arc::new(Files::default());
    let empty = Storing(|_: &str, _| ready(Ok(None)));
    let (_app, mailer) = storing(&transport, sending(), empty).await;
    let gone = carrying(vec![MailAttachment::stored("marked.pdf", "marked")]);
    let refused = mailer.send(gone).await.expect_err("nothing is stored");
    assert_eq!(
        refused.to_string(),
        "the mail's attachment names a key nothing is stored at"
    );
    assert!(refused.is_permanent());
    assert!(!printed(&refused).contains("marked"));
    assert!(transport.taken().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_mail_whose_files_cannot_be_read_now_is_kept_for_a_later_attempt() {
    let logs = LogCapture::install();
    let transport = Arc::new(Files::default());
    let mail = || carrying(vec![MailAttachment::stored("marked.pdf", "marked")]);
    let mut failed = Vec::new();

    let app = over(Arc::clone(&transport) as _, sending());
    let app = app.build_headless().await.expect("boots");
    let mailer = app.container().get::<Mailer>().expect("provided");
    failed.push((
        mailer.send(mail()).await,
        "import `nest_rs::storage::StorageModule`",
    ));

    let down = Storing(|_: &str, _| ready(Err("the store is down".into())));
    let (_app, mailer) = storing(&transport, sending(), down).await;
    failed.push((mailer.send(mail()).await, "the store is down"));

    let broken = Storing(|_: &str, _| lost());
    let (_app, mailer) = storing(&transport, sending(), broken).await;
    failed.push((mailer.send(mail()).await, "it panicked"));
    logs.expect_one(TARGET, "the storage panicked");

    let silent = Storing(|_: &str, _| pending());
    let (_app, mailer) = storing(&transport, sending(), silent).await;
    let asked = tokio::time::Instant::now();
    failed.push((mailer.send(mail()).await, "within 15s"));
    assert_eq!(asked.elapsed(), Duration::from_secs(15));

    for (sent, said) in failed {
        let failed = sent.expect_err(said);
        assert!(matches!(failed, MailError::StorageUnavailable(_)), "{said}");
        assert!(!failed.is_permanent(), "{said}");
        let printed = printed(&failed);
        assert!(printed.contains(said), "{printed}");
        assert!(!printed.contains("marked"), "{printed}");
    }
    assert!(transport.taken().is_empty());
}
