use nest_rs_core::async_trait;

use super::smtp::SmtpMail;
use crate::folder::MailFolder;
use crate::preview::{self, Sent};
use crate::{MailDelivery, MailError, MailTransport};

/// The transport a `file:///` URL names: each mail is kept in a folder, as its server would have
/// read it and as a page a browser shows, and none is sent.
pub(crate) struct FileTransport {
    folder: MailFolder,
}

impl FileTransport {
    pub(crate) const fn new(folder: MailFolder) -> Self {
        Self { folder }
    }
}

#[async_trait]
impl MailTransport for FileTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<(), MailError> {
        let written = SmtpMail::of(delivery)?.written;
        // `<id@domain>`, whose id is a UUID: it names a file of the folder and no other.
        let id = delivery.message_id().to_string();
        let name = id.trim_start_matches('<').split('@').next();
        let name = name.unwrap_or_default().to_owned();
        let head = String::from_utf8_lossy(&written);
        let date = head.lines().find_map(|line| line.strip_prefix("Date: "));
        let sent = Sent {
            name: &name,
            from: delivery.from(),
            date: date.unwrap_or_default(),
        };
        let page = preview::page(delivery.message(), Some(&sent));
        let row = preview::row(delivery.message(), &sent);
        let folder = self.folder.clone();
        let kept = tokio::task::spawn_blocking(move || {
            let turn = folder.turn()?;
            turn.write(&format!("{name}.eml"), &written)?;
            turn.write(&format!("{name}.html"), page.as_bytes())?;
            turn.keep(&row)
        });
        kept.await
            .map_err(MailError::unavailable)?
            .map_err(MailError::unavailable)
    }

    async fn check(&self) -> Result<(), MailError> {
        let folder = self.folder.clone();
        tokio::task::spawn_blocking(move || folder.turn().map(drop))
            .await
            .map_err(MailError::unavailable)?
            .map_err(MailError::unavailable)
    }

    fn name(&self) -> &'static str {
        "file"
    }
}
