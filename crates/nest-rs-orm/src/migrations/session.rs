//! [`Session`] — the one connection that holds the lock and does the work, so neither
//! outlives the other.

use std::io;
use std::time::Duration;

use futures_util::TryStreamExt as _;
use nest_rs_core::__private::{Received, StopSignal};
use nest_rs_core::error_message;
use nest_rs_database::__private::target::ORM;
use nest_rs_database::__private::{DirectDialer, SessionId};
use sqlx::postgres::{PgConnection, PgRow, Postgres};
use sqlx::{Connection as _, Execute, Executor as _, FromRow};
use tokio::time::{Instant, sleep, timeout, timeout_at};

use super::failure::{lost, server};
use super::run::Waits;

/// How long the goodbye waits for the server.
const GOODBYE: Duration = Duration::from_secs(5);

/// How long a cancel is given before it is sent again.
const AGAIN: Duration = Duration::from_millis(250);

/// Why a statement gave no answer to go on with.
#[derive(Debug)]
pub(crate) enum Halt {
    /// A signal, and nothing runs any more.
    Stopped(Received),
    /// A signal, and the server did not answer in time: the connection is cut, and the
    /// server ends what it runs within a second.
    Cut(Received),
    Failed(sqlx::Error),
}

impl From<sqlx::Error> for Halt {
    fn from(met: sqlx::Error) -> Self {
        Self::Failed(met)
    }
}

pub(crate) struct Session {
    connection: PgConnection,
    stop: Stop,
    /// The server no longer answers on it, and ends what it ran by itself.
    cut: bool,
}

/// The process's stop signal, and what cancels a statement once it came.
struct Stop {
    signal: StopSignal,
    /// The signal, and since when the server is waited for.
    asked: Option<(Received, Instant)>,
    dialer: DirectDialer,
    /// The session, as its server knows it.
    session: SessionId,
    /// How long the server is given to stop what it runs.
    grace: Duration,
    /// How long a server that answers nothing is waited for.
    answer: Duration,
}

impl Stop {
    /// Nothing new begins once a signal came.
    fn go_on(&self) -> Result<(), Halt> {
        self.signal
            .received()
            .map_or(Ok(()), |signal| Err(Halt::Stopped(signal)))
    }

    /// What `work` answers, its statement cancelled on the server once a signal came,
    /// where `cancels`; or why no answer will come.
    async fn heard<T>(
        &mut self,
        cancels: bool,
        work: impl Future<Output = Result<T, sqlx::Error>>,
    ) -> Result<T, Halt> {
        tokio::pin!(work);
        let (signal, since) = match self.asked {
            Some(asked) => asked,
            None => tokio::select! {
                biased;
                done = &mut work => return done.map_err(Halt::Failed),
                signal = self.signal.wait() => *self.asked.insert((signal, Instant::now())),
                gone = self.gone() => return Err(Halt::Failed(gone)),
            },
        };
        let ended = timeout_at(since + self.grace, async {
            if !cancels {
                return Some((&mut work).await);
            }
            loop {
                let cancel = self.dialer.cancel(&self.session);
                tokio::pin!(cancel);
                tokio::select! {
                    biased;
                    done = &mut work => {
                        // Waited for, or it would stop the statement after this one.
                        drop((&mut cancel).await);
                        return Some(done);
                    }
                    // No connection is left to ask with: the cut does it.
                    sent = &mut cancel => if sent.is_err() { return None },
                }
                // A cancel that arrives before the statement does is lost.
                tokio::select! {
                    biased;
                    done = &mut work => return Some(done),
                    () = sleep(AGAIN) => {}
                }
            }
        })
        .await;
        match ended {
            Ok(Some(Err(met))) if server(&met).is_some_and(|met| met.code() == "57014") => {
                Err(Halt::Stopped(signal))
            }
            Ok(Some(done)) => done.map_err(Halt::Failed),
            Ok(None) | Err(_) => Err(Halt::Cut(signal)),
        }
    }

    /// Why no answer will come, once that is known: the server no longer holds the session, or
    /// answers no second connection either. Nothing says so on the session itself, whose socket
    /// sqlx opens with no keepalive.
    async fn gone(&self) -> sqlx::Error {
        loop {
            sleep(self.answer / 10).await;
            let why = match self.dialer.holds(&self.session, self.answer).await {
                Ok(true) => continue,
                Ok(false) => "the server no longer holds the session".to_owned(),
                Err(met) => format!(
                    "a second connection got none in {:?} either: {}",
                    self.answer,
                    error_message(&met)
                ),
            };
            return io::Error::other(why).into();
        }
    }
}

impl Session {
    /// The one `dialer` opened, which `signal` stops.
    pub(crate) fn new(
        (connection, session): (PgConnection, SessionId),
        dialer: DirectDialer,
        signal: StopSignal,
        waits: &Waits,
    ) -> Self {
        Self {
            connection,
            stop: Stop {
                signal,
                asked: None,
                dialer,
                session,
                grace: waits.stop,
                answer: waits.answer,
            },
            cut: false,
        }
    }

    pub(crate) fn is_cut(&self) -> bool {
        self.cut
    }

    pub(crate) fn dialer(&self) -> &DirectDialer {
        &self.stop.dialer
    }

    pub(crate) fn go_on(&self) -> Result<(), Halt> {
        self.stop.go_on()
    }

    /// Wait for `duration`, or for the signal.
    pub(crate) async fn pause(&self, duration: Duration) -> Result<(), Halt> {
        match timeout(duration, self.stop.signal.wait()).await {
            Ok(signal) => Err(Halt::Stopped(signal)),
            Err(_elapsed) => Ok(()),
        }
    }

    /// The rows a statement of the framework's own answers, never cancelled.
    pub(crate) async fn ask<'q, T>(
        &mut self,
        statement: impl Execute<'q, Postgres> + 'q,
    ) -> Result<Vec<T>, Halt>
    where
        T: for<'r> FromRow<'r, PgRow>,
    {
        // Given up on before it answers, it leaves no session to go on with.
        let cut = std::mem::replace(&mut self.cut, true);
        let rows = self.connection.fetch_all(statement);
        let rows = self.stop.heard(false, rows).await;
        self.cut = cut;
        let rows = self.noted(rows)?;
        Ok(rows.iter().map(T::from_row).collect::<Result<_, _>>()?)
    }

    /// Whether what `asked` asks is so.
    pub(crate) async fn holds(&mut self, asked: &'static str) -> Result<bool, Halt> {
        let answered: Vec<(bool,)> = self.ask(sqlx::raw_sql(asked)).await?;
        Ok(answered.contains(&(true,)))
    }

    /// Run `sql`, of a migration's file, `answered` counting the statements the server
    /// finished.
    pub(crate) async fn work(
        &mut self,
        sql: &'static str,
        answered: &mut usize,
    ) -> Result<(), Halt> {
        self.go_on()?;
        let mut answers = sqlx::raw_sql(sql).fetch_many(&mut self.connection);
        let work = async {
            while let Some(answer) = answers.try_next().await? {
                *answered += usize::from(answer.is_left());
            }
            Ok(())
        };
        let ran = self.stop.heard(true, work).await;
        drop(answers);
        self.noted(ran)
    }

    fn noted<T>(&mut self, ran: Result<T, Halt>) -> Result<T, Halt> {
        self.cut |= match &ran {
            Err(Halt::Failed(met)) => lost(met),
            Err(Halt::Cut(_)) => true,
            _ => false,
        };
        ran
    }

    /// Undo the open transaction, or leave it to the server. What a `PREPARE` made outlives
    /// it, and the next try would meet it.
    pub(crate) async fn rollback(&mut self) {
        if !self.cut {
            let undo = sqlx::raw_sql("ROLLBACK; DEALLOCATE ALL");
            self.cut = self.ask::<()>(undo).await.is_err();
        }
    }

    /// Say goodbye, so nothing runs and the lock is free once the process has exited.
    pub(crate) async fn close(mut self) {
        if self.cut {
            return;
        }
        // The server says a statement failed before it has undone it, and sqlx closes
        // without waiting: hence the ping.
        let goodbye = async {
            self.connection.ping().await?;
            self.connection.close().await
        };
        let error = match timeout(GOODBYE, goodbye).await {
            Ok(Ok(())) => return,
            Ok(Err(met)) => error_message(&met),
            Err(late) => error_message(&late),
        };
        tracing::warn!(target: ORM, error, "connection closed without a goodbye");
    }
}
