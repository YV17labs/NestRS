//! One purpose declared at two places, linked into one worker binary whose
//! queue driver is its own: the worker reads the keys, so it refuses the boot,
//! naming both. Its own binary, since every worker booted beside the pair would
//! be refused too.
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a suite fails by panicking; clippy.toml's allow-*-in-tests reaches #[test] bodies, not their helpers"
)]

#[expect(
    dead_code,
    reason = "the harness serves the suites that read back what it stores"
)]
#[path = "../harness/memory.rs"]
mod memory;

use std::sync::Arc;
use std::time::Duration;

use nest_rs_core::{App, Transport, injectable, module};
use nest_rs_encryption::{Encrypter, EncryptionConfig, EncryptionKey, Purpose, purpose};
use nest_rs_queue::{BoundConsumer, Jobs, QueueModule, QueueWorker, processor, queue};
use serde::{Deserialize, Serialize};

use crate::memory::{Memory, PLAIN};

const CARD: Purpose = purpose!("billing:card");
const AGAIN: Purpose = purpose!("billing:card");

#[derive(Clone, Serialize, Deserialize)]
struct ChargeCommand {
    account: u64,
}

#[queue(name = "charges", job = ChargeCommand, encrypted)]
struct ChargesQueue;

#[injectable]
#[derive(Default)]
struct ChargesProcessor;

#[processor]
impl ChargesProcessor {
    #[process(queue = ChargesQueue)]
    async fn charge(&self, _job: ChargeCommand) -> anyhow::Result<()> {
        Ok(())
    }
}

#[module(imports = [QueueModule], providers = [ChargesProcessor])]
struct ChargesQueueModule;

#[tokio::test]
async fn a_purpose_declared_at_two_places_refuses_a_worker_on_a_driver_of_the_apps_own() {
    assert_eq!(CARD, AGAIN);
    let ring = EncryptionConfig {
        key: Some(EncryptionKey::new([7; 32])),
        ..EncryptionConfig::default()
    };
    let memory = Memory::new(&PLAIN, Duration::from_secs(30));
    let app = App::builder()
        .provide(BoundConsumer::new(memory.consumer()))
        .provide(Jobs::new(Arc::new(memory.clone()), Encrypter::new(&ring)))
        .provide(ring)
        .module::<ChargesQueueModule>()
        .build()
        .await
        .expect("the driver checks no purpose");
    let refused = QueueWorker::new()
        .configure(app.container())
        .await
        .expect_err("each would read what the other encrypted");
    let said = format!("{refused:#}");
    for named in [
        "the purpose `billing:card` is declared at ",
        "tests/contested/main.rs:28",
        "tests/contested/main.rs:29",
    ] {
        assert!(said.contains(named), "{said}");
    }
}
