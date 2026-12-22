use laravel::container::singleton;
use serde::Serialize;

#[laravel::input]
#[derive(Serialize)]
pub struct Message {
    pub message: String,
}

#[derive(Serialize)]
pub struct Item {
    pub id: u32,
    pub message: String,
}

#[singleton]
pub struct HelloService;

impl HelloService {
    pub fn greeting(&self) -> Message {
        Message {
            message: "Hello World".to_string(),
        }
    }

    pub fn items(&self) -> Vec<Item> {
        (0..1000)
            .map(|id| Item {
                id,
                message: self.greeting().message,
            })
            .collect()
    }
}
