use nest_rs::core::{Problem, ToProblem, code};
use nest_rs::i18n::t;
use nest_rs::queue::QueueError;
use nest_rs::storage::StorageError;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("nothing was uploaded under that key")]
    NotUploaded,
    #[error("audio storage operation failed")]
    Storage(#[from] StorageError),
    #[error("audio queue operation failed")]
    Queue(#[from] QueueError),
    #[error("audio transcode record operation failed")]
    Transcodes(#[from] redis::RedisError),
}

impl ToProblem for AudioError {
    fn to_problem(&self) -> Option<Problem> {
        match self {
            AudioError::NotUploaded => {
                Some(Problem::new(404, code::NOT_FOUND).with_detail(t!("audio.not_uploaded")))
            }
            AudioError::Storage(storage) => storage.to_problem(),
            AudioError::Queue(_) | AudioError::Transcodes(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use nest_rs::queue::QueueError;

    use super::AudioError;

    #[test]
    fn display_is_an_opaque_constant_that_hides_the_backend_detail() {
        let leaky = std::io::Error::other("connect redis://cache.internal:6379 refused");
        let err = AudioError::Queue(QueueError::backend(leaky));

        assert_eq!(err.to_string(), "audio queue operation failed");
        assert!(
            !err.to_string().contains("cache.internal"),
            "the backend host must never reach the wire: {err}",
        );
        assert!(
            err.source().is_some(),
            "the underlying error stays as the source for observability",
        );
    }
}
