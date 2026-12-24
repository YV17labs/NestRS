//! [`JobCipher`] — what encrypts and reads back what a queue stores of one job.

use std::io;

use nest_rs_core::__private::reveal_secrets;
use nest_rs_encryption::{Encrypter, EncryptionError, Purpose, purpose};
use serde::Serialize;
use serde_json::Value;

use crate::{JobId, Jobs, QueueError, QueueName};

/// A job's payload, in its envelope.
pub const PAYLOAD: Purpose = purpose!("nestrs:queue:payload");
/// A job's checkpoint, in the backend's store.
pub const CHECKPOINT: Purpose = purpose!("nestrs:queue:checkpoint");

/// `value` as the JSON `queue` is handed, a `Secret` in it as what it holds —
/// refused unless it is `encrypted` before it is stored, and past
/// [`Jobs::MAX_JOB_LEN`].
pub(crate) fn written<T: Serialize>(
    queue: &QueueName,
    encrypted: bool,
    value: &T,
) -> Result<Value, QueueError> {
    let (written, secret) = reveal_secrets(|| serde_json::to_value(value));
    if secret && !encrypted {
        return Err(QueueError::ClearSecret {
            queue: queue.clone(),
        });
    }
    let written = written?;
    let mut length = Length(0);
    serde_json::to_writer(&mut length, &written)?;
    if length.0 > Jobs::MAX_JOB_LEN {
        return Err(QueueError::TooLarge {
            queue: queue.clone(),
            bytes: length.0,
        });
    }
    Ok(written)
}

/// How many bytes were written to it.
struct Length(usize);

impl io::Write for Length {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// An [`Encrypter`] bound to one job: what it wrote is read back under the same
/// queue, job id and tenant alone, so none of the three is rewritten beside it.
#[derive(Clone)]
pub(crate) struct JobCipher {
    encrypter: Encrypter,
    queue: QueueName,
    id: JobId,
    /// Empty for a job of no tenant, which no tenant's id is.
    tenant: String,
}

impl JobCipher {
    pub(crate) fn new(encrypter: Encrypter, queue: &QueueName, id: &JobId, tenant: &str) -> Self {
        Self {
            encrypter,
            queue: queue.clone(),
            id: id.clone(),
            tenant: tenant.to_owned(),
        }
    }

    /// `value` as the text to store in its place.
    pub(crate) fn encrypt(&self, purpose: Purpose, value: &Value) -> Result<Value, QueueError> {
        self.encrypter
            .encrypt(purpose, &[&self.queue, &self.id, &self.tenant], value)
            .map(Value::String)
            .map_err(|source| self.failed(source))
    }

    /// The value `stored` was encrypted from.
    pub(crate) fn decrypt(&self, purpose: Purpose, stored: &Value) -> Result<Value, QueueError> {
        stored
            .as_str()
            .ok_or(EncryptionError::Decrypt)
            .and_then(|stored| {
                self.encrypter
                    .decrypt(purpose, &[&self.queue, &self.id, &self.tenant], stored)
            })
            .map_err(|source| self.failed(source))
    }

    fn failed(&self, source: EncryptionError) -> QueueError {
        QueueError::Encryption {
            queue: self.queue.clone(),
            source,
        }
    }
}
