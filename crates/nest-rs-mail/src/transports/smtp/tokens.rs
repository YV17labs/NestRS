use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use nest_rs_core::__private::current_correlation;
use nest_rs_core::{Secret, Unanswered, error_message, with_request_scope, within};
use tokio::sync::watch;
use tokio::time::Instant;

use super::error::SmtpError;
use crate::{MailError, MailTokenSource, TARGET};

/// How long before its end a token is no longer sent: a session opened with it is
/// still to be signed in to.
const BEFORE_ITS_END: Duration = Duration::from_mins(1);

/// How long a token is asked for, whoever still waits: past every bound of the
/// endpoint's own, so it cuts only a source that hangs.
const ASKED_FOR: Duration = Duration::from_mins(1);

/// What one asking for a token ends in, shared by every mail waiting for it.
type Answer = Result<Secret<String>, Arc<MailError>>;

/// The token a user signs in with, asked of its source when none is held.
pub(super) struct SmtpTokens {
    instance: Option<&'static str>,
    user: Secret<String>,
    /// The endpoint the config names, or the app's own once the boot wired it.
    source: OnceLock<Arc<dyn MailTokenSource>>,
    /// Never held across an await.
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    held: Option<Held>,
    /// The asking in flight for as long as its sender lives.
    asking: Option<watch::Receiver<Option<Answer>>>,
}

struct Held {
    token: Secret<String>,
    /// `None` keeps it until the server refuses it.
    until: Option<Instant>,
}

impl SmtpTokens {
    pub(super) fn new(
        instance: Option<&'static str>,
        user: Secret<String>,
        source: Option<Arc<dyn MailTokenSource>>,
    ) -> Self {
        Self {
            instance,
            user,
            source: source.map(OnceLock::from).unwrap_or_default(),
            state: Arc::default(),
        }
    }

    pub(super) fn has_source(&self) -> bool {
        self.source.get().is_some()
    }

    /// Ask `source` from now on. Said once, by the boot.
    pub(super) fn ask(&self, source: Arc<dyn MailTokenSource>) {
        self.source.get_or_init(|| source);
    }

    /// The user and `token`, as they are sent.
    pub(super) fn user_and<'a>(&'a self, token: &'a Secret<String>) -> (&'a str, &'a str) {
        (self.user.expose_secret(), token.expose_secret())
    }

    /// The token held, or what the asking in flight, else one started here, answers within
    /// `wait`.
    pub(super) async fn token(&self, wait: Duration) -> Result<Secret<String>, SmtpError> {
        let mut asking = {
            let mut state = lock(&self.state);
            if let Some(token) = state.usable() {
                return Ok(token);
            }
            match &state.asking {
                Some(asking) if asking.has_changed().is_ok() => asking.clone(),
                _ => {
                    let source = self
                        .source
                        .get()
                        .ok_or_else(|| no_token("no token source is wired yet"))?;
                    let asking = self.start(Arc::clone(source));
                    state.asking.insert(asking).clone()
                }
            }
        };
        let Ok(settled) = tokio::time::timeout(wait, asking.wait_for(Option::is_some)).await else {
            return Err(SmtpError::TokenUnanswered { within: wait });
        };
        match settled.ok().and_then(|answer| answer.clone()) {
            Some(answer) => answer.map_err(SmtpError::NoToken),
            None => Err(no_token("the token source panicked")),
        }
    }

    /// Ask `source` on a task of its own, whose answer is kept whoever left. It carries the
    /// trace of the mail that asked, never its scope: the token is every mail's.
    fn start(&self, source: Arc<dyn MailTokenSource>) -> watch::Receiver<Option<Answer>> {
        let (answers, asking) = watch::channel(None);
        let state = Arc::clone(&self.state);
        let asked = ask(source, state, self.instance, answers);
        drop(match current_correlation() {
            Some(correlation) => tokio::spawn(with_request_scope(None, correlation, asked)),
            None => tokio::spawn(asked),
        });
        asking
    }

    /// Drop the token the server `refused`, unless a fresh one took its place.
    pub(super) fn forget(&self, refused: &Secret<String>) {
        lock(&self.state)
            .held
            .take_if(|held| held.token == *refused);
    }
}

impl State {
    fn usable(&self) -> Option<Secret<String>> {
        let held = self.held.as_ref()?;
        let lasts = held.until.is_none_or(|until| Instant::now() < until);
        lasts.then(|| held.token.clone())
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn no_token(why: &'static str) -> SmtpError {
    SmtpError::NoToken(Arc::new(MailError::unavailable(why)))
}

/// One asking: a token is held before it is answered, and a failure is filed here, once,
/// whoever waits for it.
async fn ask(
    source: Arc<dyn MailTokenSource>,
    state: Arc<Mutex<State>>,
    instance: Option<&'static str>,
    answers: watch::Sender<Option<Answer>>,
) {
    let asked = Instant::now();
    let failed = match within(ASKED_FOR, async { source.token().await }).await {
        Ok(Ok(fresh)) => {
            let until = fresh
                .expires_in
                .and_then(|lasts| asked.checked_add(lasts.saturating_sub(BEFORE_ITS_END)));
            let token = fresh.access_token;
            lock(&state).held = Some(Held {
                token: token.clone(),
                until,
            });
            answers.send_replace(Some(Ok(token)));
            return;
        }
        Err(Unanswered::Panicked(payload)) => {
            nest_rs_core::contained_panic!(
                target: TARGET,
                payload.as_ref(),
                "the token source panicked",
                instance = instance,
            );
            return;
        }
        Ok(Err(failed)) => failed,
        Err(_) => MailError::unavailable(SmtpError::TokenUnanswered { within: ASKED_FOR }),
    };
    tracing::warn!(
        target: TARGET,
        instance,
        error = %error_message(&failed),
        "the token source gave no token",
    );
    answers.send_replace(Some(Err(Arc::new(failed))));
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use nest_rs_core::async_trait;
    use nest_rs_testing::LogCapture;

    use super::*;
    use crate::MailToken;

    const WAIT: Duration = Duration::from_secs(10);

    /// Answers `token-1`, then `token-2`, after a second each.
    struct Counting {
        asked: AtomicU32,
        expires_in: Option<Duration>,
    }

    #[async_trait]
    impl MailTokenSource for Counting {
        async fn token(&self) -> Result<MailToken, MailError> {
            let rank = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ok(MailToken {
                access_token: format!("token-{rank}").into(),
                expires_in: self.expires_in,
            })
        }
    }

    fn lasting(expires_in: Option<Duration>) -> SmtpTokens {
        let asked = AtomicU32::new(0);
        let source = Counting { asked, expires_in };
        SmtpTokens::new(None, "ada".into(), Some(Arc::new(source)))
    }

    async fn answered(tokens: &SmtpTokens) -> String {
        let token = tokens.token(WAIT).await.expect("a token");
        token.expose_secret().clone()
    }

    #[tokio::test(start_paused = true)]
    async fn mails_waiting_for_a_token_share_one_kept_whoever_left() {
        let tokens = lasting(None);
        let leaving = tokens.token(Duration::from_millis(500));
        let (left, one, other) = tokio::join!(leaving, answered(&tokens), answered(&tokens));
        let refused = left.expect_err("cut");
        assert!(
            matches!(refused, SmtpError::TokenUnanswered { .. }),
            "{refused}"
        );
        assert_eq!([one, other], ["token-1", "token-1"]);

        let tokens = lasting(None);
        let dropped = tokio::time::timeout(Duration::from_millis(500), tokens.token(WAIT)).await;
        assert!(dropped.is_err(), "its caller left first");
        assert_eq!(answered(&tokens).await, "token-1");
    }

    #[tokio::test(start_paused = true)]
    async fn a_failure_is_shared_as_a_token_is_and_filed_once() {
        struct Sealed(AtomicU32);
        #[async_trait]
        impl MailTokenSource for Sealed {
            async fn token(&self) -> Result<MailToken, MailError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_secs(1)).await;
                Err(MailError::unavailable("the vault is sealed"))
            }
        }
        let logs = LogCapture::install_global();
        let source = Arc::new(Sealed(AtomicU32::new(0)));
        let tokens = SmtpTokens::new(Some("newsletter"), "ada".into(), Some(source.clone()));
        let left = tokens.token(Duration::from_millis(500));
        let both = tokio::join!(tokens.token(WAIT), tokens.token(WAIT), left);
        for refused in [both.0, both.1] {
            let refused = refused.expect_err("sealed");
            let said = error_message(&refused);
            assert!(said.contains("the vault is sealed"), "{said}");
        }
        both.2.expect_err("it left first");
        assert_eq!(source.0.load(Ordering::SeqCst), 1);
        let line = logs.expect_one(TARGET, "the token source gave no token");
        assert_eq!(line.level, "warn");
        assert_eq!(line.field("instance").as_deref(), Some("newsletter"));
        let error = line.field("error").unwrap_or_default();
        assert!(error.contains("the vault is sealed"), "{error}");

        tokens.token(WAIT).await.expect_err("asked again");
        assert_eq!(source.0.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_token_is_reused_until_a_minute_before_its_end() {
        let tokens = lasting(Some(Duration::from_mins(60)));
        let asked = Instant::now();
        assert_eq!(answered(&tokens).await, "token-1");
        let last = asked + Duration::from_mins(59);
        tokio::time::sleep_until(last - Duration::from_secs(1)).await;
        assert_eq!(answered(&tokens).await, "token-1");
        tokio::time::sleep_until(last).await;
        assert_eq!(answered(&tokens).await, "token-2");
    }

    #[tokio::test(start_paused = true)]
    async fn a_token_naming_no_end_is_kept_until_it_is_refused() {
        let tokens = lasting(None);
        let first = tokens.token(WAIT).await.expect("a token");
        tokio::time::sleep(Duration::from_hours(24)).await;
        assert_eq!(answered(&tokens).await, "token-1");
        tokens.forget(&first);
        assert_eq!(answered(&tokens).await, "token-2");
        // Another connection's refusal of the first says nothing of the second.
        tokens.forget(&first);
        assert_eq!(answered(&tokens).await, "token-2");
    }
}
