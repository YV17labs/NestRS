mod module;
mod processor;

pub use module::MailQueueModule;
#[cfg(feature = "events")]
pub(crate) use processor::RETRIES;
