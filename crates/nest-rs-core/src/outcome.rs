//! What running a unit, or the rest of it, came to: an [`Outcome`], either
//! [`Settled`] — the proof the unit ran or was answered — or a [`Failure`]
//! carrying the error with its whole chain.

use std::error::Error;
use std::fmt;
use std::sync::Arc;

use crate::problem::Problem;

/// What running a unit, or the rest of it, came to. The reply itself sits in
/// the edge's view of the unit.
pub type Outcome = Result<Settled, Failure>;

/// Proof that the unit ran or was answered.
///
/// Nothing outside the framework builds one: [`Next::run`](crate::Next::run)
/// returns it once the rest of the unit ran, and an edge's view mints one when
/// a layer writes the reply through it. A layer returning neither is a compile
/// error:
///
/// ```compile_fail,E0308
/// use nest_rs_core::{Interceptor, Layer, Next, Outcome, UnitContext, async_trait};
///
/// #[derive(Layer)]
/// struct ForgetfulInterceptor;
///
/// #[async_trait]
/// impl Interceptor for ForgetfulInterceptor {
///     async fn intercept(&self, cx: &mut UnitContext<'_>, next: Next<'_>) -> Outcome {
///         Ok(())
///     }
/// }
/// ```
#[must_use = "return it: it proves the unit ran or was answered"]
#[derive(Debug)]
pub struct Settled(());

/// Why a unit failed: the error with its source chain intact, shared so a layer
/// answering success above it cannot lose it, and whether the edge's view
/// already holds the answer.
///
/// A layer's `?` turns any error into one; an `anyhow::Error` or a boxed error,
/// which implement no `Error`, go through [`Failure::new`].
pub struct Failure {
    error: Arc<dyn Error + Send + Sync>,
    answer: Answer,
}

/// What the edge renders for a failure. A refusal is two states of it, never a
/// flag beside them: every layer of a unit that succeeds would pay for the flag
/// (`benches/pipeline.rs`).
#[derive(Clone)]
enum Answer {
    /// Nothing yet: the edge answers it by its one rule for an error.
    Unanswered,
    /// An exception filter's problem, which the edge renders in its standard
    /// form over whatever the view held.
    Problem(Box<Problem>),
    /// The view holds the reply a layer wrote.
    Answered,
    /// Nothing yet, to a refusal of the guard stage or the class gate, which
    /// its decider filed.
    Refused,
    /// The view holds the reply a layer wrote to such a refusal.
    RefusedAnswered,
}

impl Failure {
    /// A failure carrying `error`, every link of its chain kept as the type it
    /// is — an `anyhow::Error`'s included.
    pub fn new<E>(error: E) -> Self
    where
        E: Into<Box<dyn Error + Send + Sync>> + 'static,
    {
        Self {
            error: Arc::from(crate::boxed_error(error)),
            answer: Answer::Unanswered,
        }
    }

    /// The same failure, answered by the reply a layer wrote through the
    /// edge's view — `reply` is the proof it did. The unit stays failed.
    pub fn answered(self, reply: Settled) -> Self {
        let Settled(()) = reply;
        let answer = match self.is_refusal() {
            true => Answer::RefusedAnswered,
            false => Answer::Answered,
        };
        Self { answer, ..self }
    }

    /// Whether the edge's view already holds the answer to this failure.
    pub fn is_answered(&self) -> bool {
        matches!(self.answer, Answer::Answered | Answer::RefusedAnswered)
    }

    /// The error the unit failed with.
    pub fn error(&self) -> &(dyn Error + Send + Sync + 'static) {
        &*self.error
    }

    /// The first `E` in the error's chain, the error itself first, as every
    /// edge searches it: down to an opaque failure's cause and, beneath a link
    /// an answer boundary claims, the one link it hands on.
    pub fn find<E: Error + 'static>(&self) -> Option<&E> {
        crate::error_message::__private::find_in_chain(self.error())
    }

    /// The same failure, to be answered with `problem` in the edge's standard
    /// form, whatever its view held.
    pub(crate) fn with_problem(self, problem: Problem) -> Self {
        Self {
            answer: Answer::Problem(Box::new(problem)),
            ..self
        }
    }

    /// Say the unit's guards or its class gate refused it with this failure.
    pub(crate) fn mark_refused(&mut self) {
        self.answer = match self.is_answered() {
            true => Answer::RefusedAnswered,
            false => Answer::Refused,
        };
    }

    fn is_refusal(&self) -> bool {
        matches!(self.answer, Answer::Refused | Answer::RefusedAnswered)
    }

    /// A second handle on this failure, sharing its error.
    pub(crate) fn shared(&self) -> Self {
        Self {
            error: Arc::clone(&self.error),
            answer: self.answer.clone(),
        }
    }
}

impl fmt::Debug for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let answer = match &self.answer {
            Answer::Unanswered => "unanswered",
            Answer::Problem(_) => "problem",
            Answer::Answered => "answered",
            Answer::Refused => "refused",
            Answer::RefusedAnswered => "refused, then answered",
        };
        f.debug_struct("Failure")
            .field("error", &crate::error_message(self.error()))
            .field("answer", &answer)
            .finish()
    }
}

/// Coherent beside `From<T> for T` because `Failure` implements no `Error`.
impl<E: Error + Send + Sync + 'static> From<E> for Failure {
    fn from(error: E) -> Self {
        Self {
            error: Arc::new(error),
            answer: Answer::Unanswered,
        }
    }
}

/// `outcome` is private: its tier-2 items live here, reached only through the
/// crate's `__private`.
pub(crate) mod __private {
    use std::sync::Arc;

    use super::{Answer, Failure, Settled};
    use crate::problem::__private::{Withheld, withheld_over};
    use crate::problem::Problem;

    /// The proof an edge's view mints when a layer writes the unit's reply
    /// through it.
    pub fn settled() -> Settled {
        Settled(())
    }

    /// The problem an exception filter answered `failure` with, which the edge
    /// renders in its standard form over whatever its view held.
    pub fn caught_problem(failure: &Failure) -> Option<&Problem> {
        match &failure.answer {
            Answer::Problem(problem) => Some(problem),
            Answer::Unanswered | Answer::Answered | Answer::Refused | Answer::RefusedAnswered => {
                None
            }
        }
    }

    /// Whether the unit's guards or its class gate refused it with `failure`,
    /// which filed it: a denial any other layer raised is an error like
    /// another, and its edge files it.
    pub fn is_refusal(failure: &Failure) -> bool {
        failure.is_refusal()
    }

    /// What a `status` answer keeps from the client of `failure` that nobody
    /// filed: nothing of a refusal, else [`withheld_over`]'s.
    pub fn unfiled(failure: &Failure, status: u16) -> Option<Withheld> {
        if is_refusal(failure) {
            return None;
        }
        withheld_over(status, failure.error(), None)
    }

    /// Whether `failure` answers a `503` — the problem an exception filter
    /// answered it with, else the one its chain carries: the server could not
    /// serve the unit in time, a dependency refused or past its net, which an
    /// edge files at `warn` as it files the `503` it answers a client.
    pub fn is_unavailable(failure: &Failure) -> bool {
        caught_problem(failure)
            .or_else(|| failure.find::<Problem>())
            .is_some_and(|problem| problem.status() == 503)
    }

    /// A second handle on `failure`, sharing its error: what an edge keeps of
    /// the failure it rendered, to tell it later from one a layer put in its
    /// place. Held, it keeps the error alive, so no later failure takes its
    /// address.
    pub fn kept(failure: &Failure) -> Failure {
        failure.shared()
    }

    /// Whether `a` and `b` carry one error, however each was answered since.
    pub fn is_same_failure(a: &Failure, b: &Failure) -> bool {
        Arc::ptr_eq(&a.error, &b.error)
    }
}

#[cfg(test)]
mod tests {
    use super::__private::{caught_problem, settled};
    use super::*;
    use crate::problem::code;

    #[derive(Debug, thiserror::Error)]
    #[error("the ledger refused the write")]
    struct LedgerRefused;

    #[derive(Debug, thiserror::Error)]
    enum OrderError {
        #[error("the order could not be paid")]
        Payment(#[source] LedgerRefused),
    }

    #[test]
    fn a_failure_finds_an_error_anywhere_in_its_chain() {
        let failure = Failure::from(OrderError::Payment(LedgerRefused));
        assert!(failure.find::<OrderError>().is_some(), "itself first");
        assert!(failure.find::<LedgerRefused>().is_some(), "then its source");
        assert!(failure.find::<std::io::Error>().is_none());
    }

    #[test]
    fn an_anyhow_error_keeps_the_error_it_holds() {
        let failure = Failure::new(anyhow::Error::new(LedgerRefused).context("paying order 42"));
        assert!(failure.find::<LedgerRefused>().is_some());
        assert_eq!(
            crate::error_message(failure.error()),
            "paying order 42: the ledger refused the write"
        );
    }

    #[test]
    fn answering_a_failure_keeps_it_failed_and_its_error() {
        let failure = Failure::from(LedgerRefused);
        assert!(!failure.is_answered());
        let answered = failure.answered(settled());
        assert!(answered.is_answered());
        assert!(answered.find::<LedgerRefused>().is_some());
    }

    #[test]
    fn a_problem_supersedes_what_the_view_held() {
        let answered = Failure::from(LedgerRefused).answered(settled());
        let problem = answered.with_problem(Problem::new(409, code::CONFLICT));
        assert!(
            !problem.is_answered(),
            "the edge renders the problem instead"
        );
        assert_eq!(
            caught_problem(&problem).map(Problem::code),
            Some(code::CONFLICT)
        );
        assert!(caught_problem(&Failure::from(LedgerRefused)).is_none());
    }

    /// A failure kept is the same failure, answered or not, and one a layer
    /// raised in its place is another, the same error type and text included.
    #[test]
    fn a_kept_failure_tells_itself_from_one_raised_in_its_place() {
        use super::__private::{is_same_failure, kept};

        let failure = Failure::from(LedgerRefused);
        let held = kept(&failure);
        let answered = failure.answered(settled());
        assert!(is_same_failure(&held, &answered));
        assert!(!is_same_failure(&held, &Failure::from(LedgerRefused)));
    }

    #[test]
    fn a_shared_failure_is_the_same_error() {
        let failure = Failure::from(LedgerRefused);
        let shared = failure.shared();
        assert!(std::ptr::addr_eq(failure.error(), shared.error()));
    }

    #[test]
    fn its_debug_says_the_chain_and_never_more() {
        let failure = Failure::from(OrderError::Payment(LedgerRefused));
        assert_eq!(
            format!("{failure:?}"),
            "Failure { error: \"the order could not be paid: the ledger refused the write\", \
             answer: \"unanswered\" }"
        );
    }
}
