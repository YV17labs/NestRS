//! [`answered`] — a question put to the developer on their terminal.

use std::io::{self, BufRead as _, IsTerminal as _};

use tokio::sync::oneshot;

use super::answer::Answer;
use super::question::Question;
use crate::process;

/// Whether someone reads what this process prints, and may type.
pub(super) fn one_is_there() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// The answers of the way they choose, asked again until they do; `None` where the input ends.
pub(super) async fn answered(question: &Question) -> io::Result<Option<Vec<Answer>>> {
    process::print(&format!("\n{}\n", question.asked()))?;
    loop {
        let Some(typed) = line(&question.takes()).await? else {
            return Ok(None);
        };
        if let Some(answers) = question.chosen(typed.trim()) {
            return Ok(Some(answers.to_vec()));
        }
    }
}

/// The line typed after a prompt of what it `takes`; `None` where the input ends before.
async fn line(takes: &str) -> io::Result<Option<String>> {
    process::print(&format!("{takes}: "))?;
    let mut prompt = Prompt { is_ended: false };
    let (typed, line) = oneshot::channel();
    // The runtime waits for its own threads as it ends, and this one reads until a line comes.
    let reads = std::thread::Builder::new().spawn(move || {
        let mut line = Vec::new();
        let read = io::stdin().lock().read_until(b'\n', &mut line);
        drop(typed.send(read.map(|_| line)));
    });
    reads?;
    let line = line.await.map_err(io::Error::other)??;
    prompt.is_ended = line.ends_with(b"\n");
    // What is no text is no answer either.
    Ok((prompt.is_ended).then(|| String::from_utf8_lossy(&line).into_owned()))
}

/// A prompt, whose line this ends where nothing typed did.
struct Prompt {
    is_ended: bool,
}

impl Drop for Prompt {
    fn drop(&mut self) {
        if !self.is_ended {
            drop(process::print("\n"));
        }
    }
}
