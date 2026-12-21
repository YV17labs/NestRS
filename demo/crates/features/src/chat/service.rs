use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs::core::injectable;
use nest_rs::ws::{WsServer, serde_json};
use parking_lot::Mutex;

use crate::Subject;
use crate::chat::dtos::{ChatMessageDto, SendMessageDto};
use crate::chat::ws::ChatGateway;

const HISTORY_CAPACITY: usize = 256;

#[injectable]
pub struct ChatService {
    #[inject]
    server: Arc<WsServer<ChatGateway>>,
    history: Mutex<VecDeque<ChatMessageDto>>,
    present: AtomicUsize,
}

impl ChatService {
    pub fn connected(&self) {
        self.present.fetch_add(1, Ordering::Relaxed);
    }

    pub fn disconnected(&self) {
        self.present.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn present(&self) -> usize {
        self.present.load(Ordering::Relaxed)
    }

    pub fn record(
        &self,
        author: Subject,
        message: SendMessageDto,
    ) -> Result<ChatMessageDto, serde_json::Error> {
        let stored = ChatMessageDto {
            author,
            text: message.text,
        };
        let mut history = self.history.lock();
        if history.len() >= HISTORY_CAPACITY {
            history.pop_front();
        }
        history.push_back(stored.clone());
        let total = history.len();
        drop(history);

        let reached = self.server.broadcast("message", &stored)?;
        tracing::debug!(
            target: crate::chat::TARGET,
            total,
            reached,
            "chat message recorded and broadcast",
        );
        Ok(stored)
    }

    pub fn history(&self) -> Vec<ChatMessageDto> {
        self.history.lock().iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_returns_history() {
        let svc = ChatService {
            server: Arc::new(WsServer::default()),
            history: Mutex::new(VecDeque::new()),
            present: AtomicUsize::new(0),
        };
        let ada = Subject::User(uuid::Uuid::now_v7());
        let stored = svc
            .record(
                ada.clone(),
                SendMessageDto {
                    text: "hello".into(),
                },
            )
            .expect("broadcast serializes a two-field DTO");
        assert_eq!(stored.author, ada);
        assert_eq!(stored.text, "hello");
        assert_eq!(svc.history().len(), 1);
    }
}
