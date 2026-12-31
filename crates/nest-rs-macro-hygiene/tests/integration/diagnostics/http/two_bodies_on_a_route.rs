//! A request has one body, which the first parameter reading it takes whole.

use nest_rs::http::{Json, RawBody, UploadedFile, controller, routes, upload};

#[upload]
struct CoverDto {
    #[file(max_bytes = 1024, accept = ["image/png"])]
    file: UploadedFile,
}

#[controller(path = "/covers")]
struct CoversController;

#[routes]
impl CoversController {
    #[post("/")]
    #[public]
    async fn beside_json(&self, cover: CoverDto, title: Json<String>) -> String {
        format!("{:?} {}", cover.file, title.0)
    }

    #[post("/raw")]
    #[public]
    async fn beside_raw(&self, bytes: RawBody, cover: CoverDto) -> String {
        format!("{:?} {}", cover.file, bytes.0.len())
    }
}

fn main() {}
