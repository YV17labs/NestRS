use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use lettre::Message;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::dialer::SmtpDialer;
use super::error::SmtpError;
use super::session::SmtpSession;

/// How long a connection is worth reusing: a server closes an idle one after
/// minutes at best, and many after one.
const IDLE: Duration = Duration::from_secs(60);

/// The connections open to the server, reused from one mail to the next.
///
/// A send owns the connection it runs on and gives it back only once its
/// transaction ended: one dropped midway takes its connection with it, so no
/// other mail is spoken into its transaction.
pub(super) struct SmtpPool {
    dialer: SmtpDialer,
    /// One permit a connection in use. An idle one holds none, and is always
    /// taken before one is opened, so the permits bound what is open.
    places: Semaphore,
    /// The places queued mails may hold, taken before one of `places`: all but
    /// one, since each may hold its connection for minutes while somebody waits on
    /// a mail sent at once.
    queued: Semaphore,
    /// Never held across an await; the most recently used last.
    idle: Mutex<Vec<Idle>>,
}

struct Idle {
    session: SmtpSession,
    since: Instant,
}

impl SmtpPool {
    pub(super) fn new(dialer: SmtpDialer, max_connections: u32) -> Self {
        let places = max_connections as usize;
        Self {
            dialer,
            places: Semaphore::new(places),
            // A pool of one is shared, else the queue would never send.
            queued: Semaphore::new(places.saturating_sub(1).max(1)),
            idle: Mutex::default(),
        }
    }

    /// Hand `mail` over on an idle connection, else on one opened for it. A
    /// reused one the server gave up before it took the mail is replaced, once.
    pub(super) async fn send(&self, mail: &Message, queued: bool) -> Result<(), SmtpError> {
        // `None` only if the places were closed, which nothing does.
        let _queued = if queued {
            self.queued.acquire().await.ok()
        } else {
            None
        };
        let _place = self.places.acquire().await.ok();
        if let Some(reused) = self.reusable() {
            let sent = self.send_on(reused, mail).await;
            if !matches!(&sent, Err(failed) if failed.is_given_up()) {
                return sent;
            }
        }
        self.send_on(SmtpSession::open(&self.dialer).await?, mail)
            .await
    }

    /// Say goodbye on every idle connection at once: each waits for its answer no
    /// longer than one command, so all of them do.
    pub(super) async fn close(&self) {
        let mut goodbyes = JoinSet::new();
        for idle in std::mem::take(&mut *self.idle()) {
            goodbyes.spawn(idle.session.quit());
        }
        while goodbyes.join_next().await.is_some() {}
    }

    async fn send_on(&self, mut session: SmtpSession, mail: &Message) -> Result<(), SmtpError> {
        let sent = session.send(mail).await;
        if session.is_usable() {
            self.idle().push(Idle {
                session,
                since: Instant::now(),
            });
        }
        sent
    }

    /// The idle connection used last, or none where it is too old, as every other
    /// then is.
    fn reusable(&self) -> Option<SmtpSession> {
        let mut idle = self.idle();
        match idle.pop() {
            Some(last) if last.since.elapsed() < IDLE => Some(last.session),
            _ => {
                idle.clear();
                None
            }
        }
    }

    fn idle(&self) -> MutexGuard<'_, Vec<Idle>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
