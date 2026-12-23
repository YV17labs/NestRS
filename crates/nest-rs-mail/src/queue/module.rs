use nest_rs_core::module;

use super::processor::MailProcessor;
use crate::MailModule;

/// Sends every mail pushed on [`MailQueue`](crate::MailQueue): a worker imports it
/// beside its queue backend.
///
/// A mail the server refuses for good is dead at its first attempt; any other
/// failure is tried again, twenty times over about an hour. An attempt waits ten
/// minutes at most for the server, whatever
/// [`send_timeout`](crate::MailConfig::send_timeout) says: no one waits on it.
/// The connections it may hold are
/// [`max_connections`](crate::MailConfig::max_connections)'s to say.
#[module(imports = [MailModule], providers = [MailProcessor])]
pub struct MailQueueModule;
