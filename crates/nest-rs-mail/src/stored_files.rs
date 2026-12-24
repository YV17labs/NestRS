use std::error::Error;
use std::time::Duration;

use nest_rs_core::{Unanswered, async_trait, contained_panic, within};

use crate::{MailAttachment, MailError, TARGET};

/// The most the files of one mail hold together, each read whole in memory: what Gmail lets
/// a mail carry, and past what many servers take.
const TOGETHER: usize = 25 * 1024 * 1024;

/// Where the mailers of an app read the files their mails name by a key: what the storage
/// it opens is bound as.
#[async_trait]
pub trait StoredFiles: Send + Sync + 'static {
    /// What is stored at `key`, `None` where nothing is. Past `most` bytes the rest is left
    /// unread, and what is answered is longer than `most`.
    async fn read(
        &self,
        key: &str,
        most: usize,
    ) -> Result<Option<Vec<u8>>, Box<dyn Error + Send + Sync>>;
}

/// Read each of `files` that `stored` keeps, all within `wait`, and refuse those past
/// [`TOGETHER`].
pub(crate) async fn read(
    files: &mut [MailAttachment],
    stored: Option<&dyn StoredFiles>,
    wait: Duration,
) -> Result<(), MailError> {
    let why = match within(wait, held(files, stored)).await {
        Ok(read) => return read,
        Err(Unanswered::Panicked(payload)) => {
            contained_panic!(target: TARGET, payload.as_ref(), "the storage panicked");
            "it panicked".to_owned()
        }
        Err(_) => format!("it did not hand the mail's files over within {wait:?}"),
    };
    Err(MailError::StorageUnavailable(why.into()))
}

async fn held(
    files: &mut [MailAttachment],
    stored: Option<&dyn StoredFiles>,
) -> Result<(), MailError> {
    let mut left = TOGETHER;
    for file in files {
        if let Some(key) = file.key() {
            let stored = stored.ok_or_else(unopened)?;
            let read = stored.read(key, left).await;
            let content = read.map_err(MailError::StorageUnavailable)?;
            file.hold(content.ok_or(MailError::invalid(
                "attachment",
                "names a key nothing is stored at",
            ))?);
        }
        let held = file.content().map_or(0, <[u8]>::len);
        left = left.checked_sub(held).ok_or(MailError::invalid(
            "attachment",
            "brings its files past the 25 MiB a mail carries: write where to download it instead",
        ))?;
    }
    Ok(())
}

fn unopened() -> MailError {
    MailError::StorageUnavailable(
        "this app opens no storage: import `nest_rs::storage::StorageModule` where its mails are \
         sent"
            .into(),
    )
}
