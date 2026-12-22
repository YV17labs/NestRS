pub const TARGET: &str = "features::audio";

mod commands;
mod config;
mod dtos;
mod error;
mod module;
mod service;
mod transcode_state;
mod transcodes;
mod transcoding;

pub mod http;
pub mod mcp;
pub mod queue;
pub mod schedule;

pub use commands::{AUDIO_QUEUE, AudioQueue, TranscodeCommand};
pub use config::{AudioConfig, SEED_OPEN};
pub use dtos::{
    DirectUploadDto, PresignedUrlDto, StreamResumeDto, TranscodeDto, TranscodeProgressDto,
};
pub use module::AudioModule;
pub use service::AudioService;
pub use transcode_state::TranscodeState;
pub use transcodes::Transcodes;
pub use transcoding::Transcoding;

pub use http::AudioHttpModule;
pub use mcp::AudioMcpModule;
pub use queue::AudioQueueModule;
pub use schedule::AudioScheduleModule;
