use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use nest_rs::core::injectable;
use parking_lot::Mutex;

use crate::Subject;
use crate::chat::dtos::{ChatMessageDto, SendMessageDto};

const HISTORY_CAPACITY: usize = 256;

#[injectable]
#[derive(Default)]
pub struct ChatService {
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

    pub fn record(&self, author: Subject, message: SendMessageDto) -> ChatMessageDto {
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
        tracing::debug!(target: crate::chat::TARGET, total, "chat message recorded");
        stored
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
        let svc = ChatService::default();
        let ada = Subject::User(uuid::Uuid::now_v7());
        let stored = svc.record(
            ada.clone(),
            SendMessageDto {
                text: "hello".into(),
            },
        );
        assert_eq!(stored.author, ada);
        assert_eq!(stored.text, "hello");
        assert_eq!(svc.history().len(), 1);
    }
}
