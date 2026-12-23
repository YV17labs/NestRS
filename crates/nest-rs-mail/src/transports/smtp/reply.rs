use std::io;

use lettre::transport::smtp::extension::ServerInfo;
use lettre::transport::smtp::response::{Category, Code, Detail, Response, Severity};
use tokio::io::{AsyncBufRead, AsyncBufReadExt as _, AsyncReadExt as _};

use super::error::{Refusal, SmtpError, Step};

/// The most one reply may hold, its line endings included.
const LONGEST: u64 = 100_000;

/// What the server answered: its code, read by its first digit (RFC 5321
/// §4.3.2), and the text of each of its lines. No `Debug`: it holds the server's
/// words.
///
/// lettre's own reader takes a `571` for no answer
/// (`.claude/upstream/lettre.md`).
pub(super) struct Reply {
    code: u16,
    lines: Vec<String>,
}

impl Reply {
    /// The server's next reply, whole: its last line is the one whose code no `-`
    /// follows.
    pub(super) async fn read(
        stream: &mut (impl AsyncBufRead + Unpin),
        step: Step,
    ) -> Result<Self, SmtpError> {
        let unreadable = || SmtpError::Unreadable { step };
        let mut capped = stream.take(LONGEST);
        let mut code = None;
        let mut lines = Vec::new();
        loop {
            let mut read = Vec::new();
            capped
                .read_until(b'\n', &mut read)
                .await
                .map_err(|error| SmtpError::lost(step, &error))?;
            if !read.ends_with(b"\n") {
                return Err(if capped.limit() == 0 {
                    unreadable()
                } else {
                    SmtpError::lost(step, &io::ErrorKind::UnexpectedEof.into())
                });
            }
            let line = Line::read(&read).ok_or_else(unreadable)?;
            if *code.get_or_insert(line.code) != line.code {
                return Err(unreadable());
            }
            lines.push(line.text);
            if line.last {
                return Ok(Self {
                    code: line.code,
                    lines,
                });
            }
        }
    }

    pub(super) const fn code(&self) -> u16 {
        self.code
    }

    /// The refusal it is, its first line read for an enhanced code.
    pub(super) fn refusal(&self) -> Refusal {
        Refusal::new(self.code, self.lines.first().map_or("", String::as_str))
    }

    /// What the server offers, where this answers EHLO; `None` where it names
    /// itself by no word.
    pub(super) fn offered(self) -> Option<ServerInfo> {
        let code = Code::new(
            Severity::PositiveCompletion,
            Category::MailSystem,
            Detail::Zero,
        );
        ServerInfo::from_response(&Response::new(code, self.lines)).ok()
    }

    /// The challenge a 334 is, as an AUTH mechanism reads one.
    pub(super) fn challenge(self) -> Option<Response> {
        let code = Code::new(
            Severity::PositiveIntermediate,
            Category::Unspecified3,
            Detail::Four,
        );
        (self.code == 334).then(|| Response::new(code, self.lines))
    }
}

/// One line of a reply.
struct Line {
    code: u16,
    /// Whether it ends the reply.
    last: bool,
    text: String,
}

impl Line {
    fn read(line: &[u8]) -> Option<Self> {
        let (code, rest) = line.strip_suffix(b"\r\n")?.split_at_checked(3)?;
        let [b'2'..=b'5', b'0'..=b'9', b'0'..=b'9'] = code else {
            return None;
        };
        let (last, text) = match rest {
            [] => (true, rest),
            [b' ', text @ ..] => (true, text),
            [b'-', text @ ..] => (false, text),
            _ => return None,
        };
        Some(Self {
            code: code
                .iter()
                .fold(0, |read, digit| read * 10 + u16::from(digit - b'0')),
            last,
            text: String::from_utf8_lossy(text).into_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `answer` read as the reply to RCPT, said as the refusal of its code.
    async fn said(mut answer: &[u8]) -> Result<String, SmtpError> {
        Reply::read(&mut answer, Step::Rcpt)
            .await
            .map(|reply| reply.refusal().to_string())
    }

    #[tokio::test]
    async fn a_reply_is_read_by_its_first_digit_whatever_follows_it() {
        let answers: [(&[u8], &str); 5] = [
            (b"571 5.7.1 never\r\n", "571 5.7.1"),
            (b"471 4.7.1 later\r\n", "471 4.7.1"),
            (b"599 \xe9t\xe9\r\n", "599"),
            (b"550-5.1.1 no such\r\n550 5.1.1 user\r\n", "550 5.1.1"),
            (b"250\r\n", "250"),
        ];
        for (answer, expected) in answers {
            let read = said(answer)
                .await
                .unwrap_or_else(|unread| panic!("{expected}: {unread}"));
            assert_eq!(read, expected);
        }
    }

    #[tokio::test]
    async fn an_answer_that_is_no_reply_is_unreadable() {
        let endless = vec![b'2'; LONGEST as usize + 1];
        let unending = b"250-ok\r\n".repeat(LONGEST as usize / 8 + 1);
        let answers: [&[u8]; 10] = [
            b"words\r\n",
            b"25\r\n",
            b"150 wait\r\n",
            b"650 what\r\n",
            b"2x0 ok\r\n",
            b"250_ok\r\n",
            b"250 ok\n",
            b"250-ok\r\n550 no\r\n",
            &endless,
            &unending,
        ];
        for (at, answer) in answers.into_iter().enumerate() {
            let read = said(answer).await;
            assert!(
                matches!(read, Err(SmtpError::Unreadable { step: Step::Rcpt })),
                "answer {at}: {read:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_connection_closed_before_a_reply_ended_is_lost() {
        for answer in ["", "250 o", "250-ok\r\n"] {
            let read = said(answer.as_bytes()).await;
            assert!(
                matches!(
                    read,
                    Err(SmtpError::Lost {
                        step: Step::Rcpt,
                        kind: io::ErrorKind::UnexpectedEof
                    })
                ),
                "{answer:?}: {read:?}"
            );
        }
    }
}
