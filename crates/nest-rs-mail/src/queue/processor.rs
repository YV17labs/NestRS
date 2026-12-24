use std::any::TypeId;
use std::marker::PhantomData;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::time::Duration;

use nest_rs_core::__private::{
    GlobalLayers, HandlerDeclaration, MetaLevels, SiteDeclaration, SiteLayers, declare_handler,
    declare_site,
};
use nest_rs_core::{Instance, Posture};
use nest_rs_queue::__private::nest_rs_database::TransactionPolicy;
use nest_rs_queue::__private::{HandlerContext, decode, process_method, serde_json, undecodable};
use nest_rs_queue::{JobError, ProcessMethod, ProcessOptions, unit};

use crate::message::queue_of;
use crate::{MailMessage, Mailer};

/// The time RFC 5321 (4.5.3.2.6) gives a server to answer a message it was handed:
/// one cut sooner may have been accepted, and would be sent again.
const QUEUED_SEND: Duration = Duration::from_mins(10);

/// How many times a mail that failed for now is tried again.
pub(crate) const RETRIES: u32 = 20;

/// An attempt, past the send it holds.
const ATTEMPT: Duration = Duration::from_mins(11);

/// The host an attempt at a mail of `I`'s is said under.
struct MailProcessor<I>(PhantomData<fn() -> I>);

/// What drains `I`'s queue, over a pool of `max_connections`.
pub(crate) fn consumer<I: Instance>(max_connections: u32) -> ProcessMethod {
    // Leaked once a boot, as the method built from them is: a worker holds them for
    // the process's life, and a type parameter has no `static` to stand in.
    let queue: &'static str = String::leak(queue_of::<I>().into_owned());
    let handler = Box::leak(Box::new(declare_handler::<MailProcessor<I>>(
        HandlerDeclaration {
            unit: unit::JOB,
            host_name: "MailProcessor",
            method: "deliver",
            address: queue,
            posture: Posture::System,
            meta: MetaLevels::default,
        },
    )));
    let site = Box::leak(Box::new(declare_site(
        handler,
        SiteDeclaration {
            layers: SiteLayers::default,
            global: GlobalLayers::ALL,
            guard_stage: None,
            class_gate: None,
        },
    )));
    // The pool keeps one connection for a mail somebody waits on.
    let at_once = NonZeroU32::new(max_connections.saturating_sub(1)).unwrap_or(NonZeroU32::MIN);
    let options = ProcessOptions::DEFAULT
        .with_retries(RETRIES)
        .with_concurrency(at_once)
        .with_timeout(ATTEMPT)
        .with_transaction(TransactionPolicy::Pool)
        .with_encrypted(true);
    process_method(
        module_path!(),
        "MailProcessor::deliver",
        queue,
        options,
        TypeId::of::<MailProcessor<I>>,
        site,
        deliver::<I>,
    )
}

fn deliver<I: Instance>(
    payload: &serde_json::Value,
    context: HandlerContext,
) -> Pin<Box<dyn Future<Output = Result<(), JobError>> + Send + '_>> {
    Box::pin(async move {
        let mail: MailMessage =
            decode(payload).map_err(|error| undecodable(&queue_of::<I>(), &error))?;
        let mailer = context
            .container
            .get::<Mailer<I>>()
            .ok_or_else(|| JobError::abort("the app draining this queue holds no mailer for it"))?;
        mailer
            .send_queued(&context.attempt, mail, QUEUED_SEND)
            .await?;
        Ok(())
    })
}
