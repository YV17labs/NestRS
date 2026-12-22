mod config;
mod module;
mod relay;

pub use config::QueueOutboxConfig;
pub use module::{QueueOutboxModule, QueueOutboxSetup};
pub use relay::OutboxRelay;
pub use relay::arm_outbox;
