//! What follows a file is read once the handler is done with it, so an upload
//! declares one, last.

use nest_rs::http::{UploadedFile, upload};

#[upload]
struct TextAfterDto {
    #[file(max_bytes = 1024, accept = ["image/png"])]
    file: UploadedFile,
    title: String,
}

#[upload]
struct TwoFilesDto {
    #[file(max_bytes = 1024, accept = ["image/png"])]
    cover: UploadedFile,
    #[file(max_bytes = 1024, accept = ["image/png"])]
    back: UploadedFile,
}

#[upload]
struct NoFileDto {
    title: String,
}

fn main() {}
