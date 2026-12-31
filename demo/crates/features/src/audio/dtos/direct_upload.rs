use nest_rs::http::{UploadedFile, upload};

use crate::audio::service::AUDIO_CONTENT_TYPE;

#[upload]
pub struct DirectUploadDto {
    #[file(max_bytes = 50 * 1024 * 1024, accept = [AUDIO_CONTENT_TYPE])]
    pub file: UploadedFile,
}
