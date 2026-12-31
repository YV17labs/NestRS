use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream};
use nest_rs::core::{error_message, injectable};
use nest_rs::http::UploadedFile;
use nest_rs::queue::Jobs;
use nest_rs::redis::RedisConnection;
use nest_rs::storage::{Put, Storage, StorageError};
use uuid::Uuid;

use super::commands::{AUDIO_QUEUE, AudioQueue, TranscodeCommand};
use super::error::AudioError;
use super::{DirectUploadDto, PresignedUrlDto, TranscodeProgressDto, TranscodeState, Transcodes};

const PRESIGN_TTL: Duration = Duration::from_secs(15 * 60);

pub(super) const AUDIO_CONTENT_TYPE: &str = "audio/mpeg";

const TRANSCODE_POLL_ATTEMPTS: u32 = 20;
const TRANSCODE_POLL_INTERVAL: Duration = Duration::from_millis(200);

const TRANSCODE_RECORD_TTL_SECS: u64 = 24 * 60 * 60;

#[injectable]
pub struct AudioService {
    #[inject]
    jobs: Arc<Jobs>,
    #[inject]
    storage: Arc<Storage>,
    #[inject]
    transcodes: Arc<RedisConnection<Transcodes>>,
}

impl AudioService {
    pub(crate) fn derived_key(source: Uuid) -> String {
        format!("transcoded/{source}")
    }

    pub(crate) fn record_key(source: Uuid) -> String {
        format!("audio:transcoded:{source}")
    }

    pub async fn presign_upload(&self) -> Result<PresignedUrlDto, AudioError> {
        let key = Uuid::now_v7().to_string();
        let upload = self
            .storage
            .presign_put(&key, &Put::new(AUDIO_CONTENT_TYPE), PRESIGN_TTL)
            .await?;
        tracing::debug!(target: crate::audio::TARGET, %key, "minted presigned upload URL");
        Ok(PresignedUrlDto::signed(key, upload))
    }

    pub async fn enqueue_transcode(&self, file: Uuid) -> Result<(), AudioError> {
        self.storage
            .confirm::<DirectUploadDto>(&file.to_string())
            .await?
            .ok_or(AudioError::NotUploaded)?;
        self.jobs
            .push(AudioQueue, TranscodeCommand { file })
            .await?;
        tracing::debug!(target: crate::audio::TARGET, queue = AUDIO_QUEUE, "enqueued transcode job");
        Ok(())
    }

    pub async fn seed_and_enqueue(&self) -> Result<(), AudioError> {
        let file = Uuid::now_v7();
        let bytes = format!("ID3\u{4}synthetic audio source for {file}").into_bytes();
        self.storage
            .put_bytes(&file.to_string(), bytes, &Put::new(AUDIO_CONTENT_TYPE))
            .await?;
        self.enqueue_transcode(file).await?;
        Ok(())
    }

    pub async fn transcode(&self, file: Uuid) -> Result<String, AudioError> {
        let derived = Self::derived_key(file);
        let source = self
            .storage
            .get_stream(&file.to_string())
            .await?
            .map(|chunk| chunk.map_err(std::io::Error::other));
        self.storage
            .put_stream(&derived, &Put::new(AUDIO_CONTENT_TYPE), source)
            .await?;
        redis::cmd("SET")
            .arg(Self::record_key(file))
            .arg(&derived)
            .arg("EX")
            .arg(TRANSCODE_RECORD_TTL_SECS)
            .query_async::<()>(&mut RedisConnection::clone(&self.transcodes))
            .await?;
        tracing::debug!(
            target: crate::audio::TARGET,
            %file,
            derived_key = derived,
            "transcoded",
        );
        Ok(derived)
    }

    async fn recorded(&self, file: Uuid) -> Result<bool, AudioError> {
        let recorded: bool = redis::cmd("EXISTS")
            .arg(Self::record_key(file))
            .query_async(&mut RedisConnection::clone(&self.transcodes))
            .await?;
        Ok(recorded)
    }

    pub async fn store_upload(&self, file: UploadedFile) -> Result<PresignedUrlDto, AudioError> {
        let key = Uuid::now_v7().to_string();
        self.storage
            .put_stream(&key, &Put::new(file.content_type()), file)
            .await?;
        let download = self.storage.presign_get(&key, PRESIGN_TTL).await?;
        tracing::debug!(target: crate::audio::TARGET, key, "stored direct multipart upload");
        Ok(PresignedUrlDto::signed(key, download))
    }

    pub async fn open_result(
        &self,
        file: Uuid,
    ) -> Result<
        Option<impl Stream<Item = std::io::Result<Bytes>> + Send + 'static + use<>>,
        AudioError,
    > {
        match self.storage.get_stream(&Self::derived_key(file)).await {
            Ok(stream) => Ok(Some(
                stream.map(|chunk| chunk.map_err(std::io::Error::other)),
            )),
            Err(StorageError::NotFound { .. }) => Ok(None),
            Err(failed) => Err(failed.into()),
        }
    }

    pub async fn result_ready(&self, file: Uuid) -> Result<bool, AudioError> {
        let key = Self::derived_key(file);
        Ok(self.storage.head(&key).await?.is_some())
    }

    pub async fn presign_result(&self, file: Uuid) -> Result<Option<PresignedUrlDto>, AudioError> {
        let key = Self::derived_key(file);
        if self.storage.head(&key).await?.is_none() {
            return Ok(None);
        }
        let download = self.storage.presign_get(&key, PRESIGN_TTL).await?;
        Ok(Some(PresignedUrlDto::signed(key, download)))
    }

    pub fn transcode_events(
        self: Arc<Self>,
        file: Uuid,
    ) -> impl Stream<Item = TranscodeProgressDto> + Send + 'static {
        stream::unfold(0u32, move |attempt| {
            let svc = self.clone();
            async move {
                if attempt >= TRANSCODE_POLL_ATTEMPTS {
                    return None;
                }
                let event = |state: TranscodeState| TranscodeProgressDto { state, attempt };
                let ready = if attempt == 0 {
                    svc.result_ready(file).await
                } else {
                    svc.recorded(file).await
                };
                match ready {
                    Ok(true) => Some((event(TranscodeState::Ready), u32::MAX)),
                    Ok(false) => {
                        tokio::time::sleep(TRANSCODE_POLL_INTERVAL).await;
                        Some((event(TranscodeState::Pending), attempt + 1))
                    }
                    Err(e) => {
                        tracing::warn!(
                            target: crate::audio::TARGET,
                            error = %error_message(&e),
                            "transcode status poll failed",
                        );
                        Some((event(TranscodeState::Error), u32::MAX))
                    }
                }
            }
        })
    }
}
