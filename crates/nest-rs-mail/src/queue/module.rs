use std::borrow::Borrow;
use std::marker::PhantomData;

use nest_rs_config::ConfigModule;
use nest_rs_core::{
    Collecting, Container, ContainerBuilder, Instance, Module, Registering, Unnamed,
};
use nest_rs_queue::__private::attach_process_method;
use nest_rs_queue::QueueModule;

use super::processor::consumer;
use crate::instance::MailInstance;
use crate::{MailConfig, MailModule};

/// Sends every mail pushed on a mailer's queue: a worker imports it beside its
/// queue backend, `MailQueueModule` for [`MailQueue`](crate::MailQueue) and
/// `MailQueueModule<Newsletter>` for `MailQueue::of(Newsletter)`.
///
/// A mail the server refuses for good is dead at its first attempt; any other
/// failure is tried again, twenty times over about an hour. An attempt waits ten
/// minutes at most for the server, whatever
/// [`send_timeout`](crate::MailConfig::send_timeout) says: no one waits on it.
/// It sends one mail fewer at once than
/// [`max_connections`](crate::MailConfig::max_connections), and one at least.
pub struct MailQueueModule<I = Unnamed>(PhantomData<fn() -> I>);

impl<I: Instance> Module for MailQueueModule<I> {
    fn collect(builder: ContainerBuilder, _: Collecting<Self>) -> ContainerBuilder {
        builder.import::<MailModule<I>>().import::<QueueModule>()
    }

    fn register(builder: ContainerBuilder, _: Registering<Self>) -> ContainerBuilder {
        let builder = builder.import::<MailModule<I>>().import::<QueueModule>();
        match max_connections::<I>(&builder.snapshot()) {
            Ok(count) => attach_process_method(builder, consumer::<I>(count)),
            Err(refused) => builder.refuse(refused),
        }
    }
}

/// The connections `I`'s mailer may open, held to their range whatever transport
/// it is bound to.
fn max_connections<I: Instance>(container: &Container) -> anyhow::Result<u32> {
    let held = ConfigModule::resolved_for::<I, MailConfig>(container)?;
    let config: &MailConfig = (*held).borrow();
    let instance = MailInstance::of::<I>();
    Ok(MailConfig::MAX_CONNECTIONS.check(instance.namespace(), config.max_connections)?)
}
