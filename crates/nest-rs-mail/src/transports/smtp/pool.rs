use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, Semaphore, SemaphorePermit};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::task::AbortOnDropHandle;

use super::dialer::SmtpDialer;
use super::error::SmtpError;
use super::mail::SmtpMail;
use super::session::SmtpSession;

/// How long a connection is worth reusing: a server closes an idle one after
/// minutes at best, and many after one.
const IDLE: Duration = Duration::from_secs(60);

/// The most mails one connection carries: a server ends one past a count of its
/// own, a hundred for many.
const MAILS_A_CONNECTION: u32 = 100;

/// The connections open to the server, reused from one mail to the next.
///
/// A send owns the connection it runs on and gives it back only once the server
/// accepted its mail: one that fails, or is dropped midway, takes its connection
/// with it, so no other mail is spoken into its transaction.
pub(super) struct SmtpPool {
    dialer: SmtpDialer,
    /// One permit a connection in use. An idle one holds none, and is always
    /// taken before one is opened, so the permits bound what is open.
    places: Semaphore,
    /// The places queued mails may hold, taken before one of `places`: all but
    /// one, since each may hold its connection for minutes while somebody waits on
    /// a mail sent at once.
    queued: Semaphore,
    idle: Arc<Idling>,
    /// The task saying goodbye to what stays idle, from the first connection left
    /// so; it ends with the pool.
    goodbyes: OnceLock<AbortOnDropHandle<()>>,
}

/// A mail written for the wire, holding its place among the connections.
pub(crate) struct SmtpPlaced<'a> {
    mail: SmtpMail,
    _queued: Option<SemaphorePermit<'a>>,
    _held: Option<SemaphorePermit<'a>>,
}

/// The connections no mail is using.
#[derive(Default)]
struct Idling {
    /// Never held across an await; the one used longest ago first.
    sessions: Mutex<Vec<Idle>>,
    added: Notify,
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
            idle: Arc::default(),
            goodbyes: OnceLock::new(),
        }
    }

    pub(super) const fn dialer(&self) -> &SmtpDialer {
        &self.dialer
    }

    /// `mail`, once a connection is its own to take.
    pub(super) async fn placed(&self, mail: SmtpMail, queued: bool) -> SmtpPlaced<'_> {
        // `None` only if the places were closed, which nothing does.
        let queued = if queued {
            self.queued.acquire().await.ok()
        } else {
            None
        };
        SmtpPlaced {
            mail,
            _queued: queued,
            _held: self.places.acquire().await.ok(),
        }
    }

    /// Hand the mail over on an idle connection, else on one opened for it. A
    /// reused one the server gave up before it took the mail is replaced, once.
    pub(super) async fn send(&self, placed: &SmtpPlaced<'_>) -> Result<(), SmtpError> {
        if let Some(reused) = self.idle.reuse() {
            let sent = self.send_on(reused, placed).await;
            if !matches!(&sent, Err(failed) if failed.is_given_up()) {
                return sent;
            }
        }
        self.send_on(SmtpSession::open(&self.dialer).await?, placed)
            .await
    }

    /// Open a session, signed in, and leave it at once. It takes the place of an idle
    /// connection where there is one, told goodbye first.
    pub(super) async fn check(&self) -> Result<(), SmtpError> {
        let _place = self.places.acquire().await.ok();
        if let Some(idle) = self.idle.reuse() {
            idle.quit(Duration::ZERO).await;
        }
        let session = SmtpSession::open(&self.dialer).await?;
        session.quit(Duration::ZERO).await;
        Ok(())
    }

    /// Say goodbye on every idle connection at once: each waits for its answer no
    /// longer than one command, so all of them do.
    pub(super) async fn close(&self) {
        let mut goodbyes = JoinSet::new();
        for idle in std::mem::take(&mut *self.idle.sessions()) {
            goodbyes.spawn(idle.session.quit(self.dialer.command_timeout));
        }
        while goodbyes.join_next().await.is_some() {}
    }

    async fn send_on(
        &self,
        session: SmtpSession,
        placed: &SmtpPlaced<'_>,
    ) -> Result<(), SmtpError> {
        let session = session.send(&placed.mail).await?;
        if session.carried() >= MAILS_A_CONNECTION {
            session.quit(Duration::ZERO).await;
            return Ok(());
        }
        self.idle.push(session);
        self.goodbyes.get_or_init(|| {
            let idle = Arc::clone(&self.idle);
            // It files nothing, so it carries no span.
            AbortOnDropHandle::new(tokio::spawn(async move { idle.say_goodbyes().await }))
        });
        Ok(())
    }
}

impl Idling {
    fn push(&self, session: SmtpSession) {
        {
            let mut sessions = self.sessions();
            // Read under the lock, so the list keeps its order.
            let since = Instant::now();
            sessions.push(Idle { session, since });
        }
        self.added.notify_one();
    }

    /// The connection used last, or none where it is too old, as every other then
    /// is: each is left to its goodbye.
    fn reuse(&self) -> Option<SmtpSession> {
        let last = self.sessions().pop_if(|last| last.since.elapsed() < IDLE)?;
        Some(last.session)
    }

    /// Say goodbye on each connection once it has been idle for [`IDLE`], for ever.
    async fn say_goodbyes(&self) {
        loop {
            let oldest = self.sessions().first().map(|idle| idle.since);
            match oldest {
                None => self.added.notified().await,
                Some(since) => {
                    tokio::time::sleep_until(since + IDLE).await;
                    for expired in self.expired() {
                        expired.session.quit(Duration::ZERO).await;
                    }
                }
            }
        }
    }

    fn expired(&self) -> Vec<Idle> {
        let mut sessions = self.sessions();
        let expired = sessions.partition_point(|idle| idle.since.elapsed() >= IDLE);
        sessions.drain(..expired).collect()
    }

    fn sessions(&self) -> MutexGuard<'_, Vec<Idle>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
