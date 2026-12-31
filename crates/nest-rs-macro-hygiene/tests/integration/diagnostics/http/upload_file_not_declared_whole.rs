//! A file says how large it may be and what it may be, and nothing beside.

use nest_rs::http::{UploadedFile, upload};

#[upload]
struct NoSizeDto {
    #[file(accept = ["image/png"])]
    file: UploadedFile,
}

#[upload]
struct NoTypeDto {
    #[file(max_bytes = 1024)]
    file: UploadedFile,
}

#[upload]
struct RenamedDto {
    #[serde(rename = "cover")]
    #[file(max_bytes = 1024, accept = ["image/png"])]
    file: UploadedFile,
}

#[upload(max_bytes = 1024)]
struct ArgumentDto {
    #[file(accept = ["image/png"])]
    file: UploadedFile,
}

fn main() {}
