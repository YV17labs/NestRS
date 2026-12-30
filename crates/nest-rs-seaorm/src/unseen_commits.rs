//! [`UnseenCommits`] — the commits of a unit on the pool that nothing answered yet.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use nest_rs_database::Unhonoured;

use crate::target::ORM;

/// The commits made in a unit on the pool, a block's or a write's, which nothing
/// answered: should its body fail before one is, what it wrote may have landed.
#[derive(Debug, Default)]
pub(crate) struct UnseenCommits {
    awaited: AtomicUsize,
    /// Whether a line said that one is in doubt.
    said: AtomicBool,
}

impl UnseenCommits {
    /// A `COMMIT` is sent.
    pub(crate) fn sent(&self) {
        self.awaited.fetch_add(1, Ordering::Relaxed);
    }

    /// One sent was answered, made or refused.
    pub(crate) fn answered(&self) {
        self.awaited.fetch_sub(1, Ordering::Relaxed);
    }

    /// One is in doubt, and a line said so.
    pub(crate) fn said(&self) {
        self.said.store(true, Ordering::Relaxed);
    }

    /// Why the unit of `transport`, whose body failed, may not run again: said here
    /// where no line said it.
    pub(crate) fn doubt(&self, transport: &'static str) -> Option<Unhonoured> {
        let said = self.said.load(Ordering::Relaxed);
        if !said && self.awaited.load(Ordering::Relaxed) == 0 {
            return None;
        }
        if !said {
            tracing::error!(
                target: ORM,
                transport,
                outcome = "in_doubt",
                "the unit failed over a commit it saw no answer to; its writes may have landed",
            );
        }
        Some(Unhonoured::IN_DOUBT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_over_a_commit_nothing_answered_is_in_doubt_and_one_line_says_it() {
        for (sent, answered, said, in_doubt, lines) in [
            (0, 0, false, false, 0),
            (1, 1, false, false, 0),
            (2, 1, false, true, 1),
            (1, 0, true, true, 0),
            // Said past its net, and answered since: its caller was told the doubt.
            (1, 1, true, true, 0),
        ] {
            let logs = nest_rs_testing::LogCapture::install();
            let commits = UnseenCommits::default();
            (0..sent).for_each(|_| commits.sent());
            (0..answered).for_each(|_| commits.answered());
            if said {
                commits.said();
            }
            let why = in_doubt.then_some(Unhonoured::IN_DOUBT);
            assert_eq!(commits.doubt("ws"), why);
            let filed = logs.events_at(tracing::Level::ERROR);
            assert_eq!(filed.len(), lines, "{filed:?}");
        }
    }
}
