//! A type the first bytes cannot tell, or one a browser runs, is no type to
//! accept.

use nest_rs::http::{UploadedFile, upload};

#[upload]
struct DrawingDto {
    #[file(max_bytes = 1024, accept = ["image/svg+xml"])]
    file: UploadedFile,
}

#[upload]
struct EmptyDto {
    #[file(max_bytes = 0, accept = ["image/png"])]
    file: UploadedFile,
}

fn main() {}
