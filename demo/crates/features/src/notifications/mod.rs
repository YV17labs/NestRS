pub const TARGET: &str = "features::notifications";

mod commands;
mod entity;
mod module;
mod service;

pub mod http;
pub mod queue;
pub mod schedule;
pub mod ws;

pub use commands::{NotificationsQueue, NotifyCommand};
pub use entity::*;
pub use module::NotificationsModule;
pub use service::*;

pub use http::NotificationsHttpModule;
pub use queue::NotificationsQueueModule;
pub use schedule::NotificationsScheduleModule;
pub use ws::NotificationsWsModule;
