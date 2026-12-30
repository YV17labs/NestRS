//! What is kept of a refused job is an operator's, whatever language its push spoke.

use nest_rs::core::{Container, inventory};
use nest_rs::prelude::*;
use nest_rs::queue::__private::consume::{self, Delivery};
use nest_rs::queue::{Capabilities, ProcessMethod, QueueBackend, QueueName, processor, queue};
use nest_rs::testing::{LogCapture, TestApp};
use serde_json::{Value, json};

#[input]
#[derive(Clone)]
struct NoteCommand {
    #[validate(length(max = 5, message = t!("orders.note", max = 5)))]
    note: String,
    #[validate(length(max = 4))]
    city: String,
}

#[queue(name = "notes", job = NoteCommand)]
struct NotesQueue;

#[injectable]
#[derive(Default)]
struct NotesProcessor;

#[processor]
impl NotesProcessor {
    #[process(queue = NotesQueue)]
    async fn note(&self, _note: NoteCommand) -> anyhow::Result<()> {
        Ok(())
    }
}

#[module]
struct NotesModule;

static BACKEND: QueueBackend = QueueBackend::new("bare", Capabilities::NONE);

#[tokio::test]
async fn a_refused_jobs_record_holds_its_sentences_in_english() {
    let _app = TestApp::for_module::<NotesModule>().await.expect("boots");
    let logs = LogCapture::install();
    let mut delivery = Delivery::new(
        &BACKEND,
        QueueName::new("notes").expect("a valid name"),
        json!({
            "v": 1, "id": "01890a5d-ac96-774b-bcce-b302099a8057", "baggage": "locale=fr",
            "payload": { "note": "sk_live_51", "city": "sk_live_51" },
        }),
    );
    let method = inventory::iter::<ProcessMethod>()
        .find(|method| method.name() == "NotesProcessor::note")
        .expect("submitted");
    let container = Container::builder().provide(NotesProcessor).build();
    consume::attempt(method, &mut delivery, container.expect("builds"), None).await;

    let line = logs.expect_one(
        nest_rs::queue::TARGET,
        "job dead-lettered: non-retryable failure",
    );
    let kept = line.field("errors").expect("the fields are filed");
    let kept: Value = serde_json::from_str(&kept).expect("JSON");
    assert_eq!(
        kept,
        json!({
            "city": [{ "code": "length", "message": "length must be at most 4" }],
            "note": [{ "code": "length", "message": "Your note is longer than 5 characters." }],
        })
    );
}
