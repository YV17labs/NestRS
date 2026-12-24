use nest_rs_core::module;
use nest_rs_mail::__private::StoredFiles as _;
use nest_rs_mail::{MailAttachment, MailConfig, MailModule, Mailer, mail};
use nest_rs_storage::{Put, Storage, StorageConfig, StorageModule};
use nest_rs_testing::{HeadlessApp, HttpsPeer, PeerAnswer, TestAuthority};

#[mail(subject = "Your invoice", text = "It is due in thirty days.")]
struct InvoiceMail {
    invoice: MailAttachment,
}

#[module(imports = [MailModule, StorageModule::for_root(in_memory())])]
struct InvoicesModule;

fn in_memory() -> StorageConfig {
    StorageConfig {
        url: "memory:///invoices".into(),
        ..StorageConfig::default()
    }
}

#[tokio::test]
async fn a_mail_carries_what_the_app_s_storage_holds_or_the_one_a_test_stands_in() {
    let (opened, stood_in) = (HeadlessApp::builder(), HeadlessApp::builder());
    let double = Storage::connect(&in_memory()).await.expect("memory opens");
    for app in [opened, stood_in.override_value(double)] {
        let app = app
            .provide(MailConfig {
                from: "no-reply@acme.test".parse().ok(),
                ..MailConfig::default()
            })
            .module::<InvoicesModule>()
            .mail_capture()
            .build_headless()
            .await
            .expect("boots");
        let storage = app.container().get::<Storage>().expect("provided");
        let mailer = app.container().get::<Mailer>().expect("provided");
        let put = Put::new("application/pdf");
        storage.put_bytes("42", "%PDF", &put).await.expect("stored");
        let mail = |key| {
            let invoice = MailAttachment::stored("invoice.pdf", key);
            InvoiceMail { invoice }.to("ada@acme.test").expect("a mail")
        };

        mailer.send(mail("42")).await.expect("sent");
        let sent = app.mail().assert_sent::<InvoiceMail>("ada@acme.test");
        assert_eq!(sent.attachments()[0].content(), Some(b"%PDF".as_slice()));
        for nothing in ["43", ""] {
            let refused = mailer.send(mail(nothing)).await.expect_err("no such file");
            assert!(refused.is_permanent(), "{nothing:?}: {refused:?}");
        }
    }
}

/// A bucket's empty listing, as S3 answers the proof of a client that opens.
const EMPTY: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
    <ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>bucket</Name>\
    <KeyCount>0</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false</IsTruncated>\
    </ListBucketResult>";

#[tokio::test]
async fn a_file_is_read_no_further_than_asked_and_a_store_that_refuses_is_no_missing_file() {
    let authority = TestAuthority::new();
    let endless = PeerAnswer::Parted {
        status: 200,
        headers: Vec::new(),
        first: vec![7; 2000],
        second: vec![7; 2000],
    };
    let script = [
        PeerAnswer::body(200, EMPTY),
        endless,
        PeerAnswer::status(403),
    ];
    let peer = HttpsPeer::answering(&authority.server(&["127.0.0.1"]), script).await;
    let storage = Storage::connect(&StorageConfig {
        url: "s3://bucket".into(),
        endpoint: Some(peer.url("")),
        access_key: "key".into(),
        secret_key: "secret".into(),
        tls: authority.client_tls(),
        ..StorageConfig::default()
    })
    .await
    .expect("the bucket lists");

    let read = storage.read("a", 1000).await.expect("read");
    assert_eq!(read.map(|content| content.len()), Some(2000));
    storage.read("a", 1000).await.expect_err("refused");
}
