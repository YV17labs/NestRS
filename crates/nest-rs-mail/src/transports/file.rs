use std::io;

use nest_rs_core::{Instance, async_trait};

use super::smtp::SmtpMail;
use crate::folder::{MailFolder, Turn};
use crate::preview::{self, Sent};
use crate::{MailDelivery, MailError, MailReceipt, MailTransport};

/// The transport a `file:///` URL names: each mail is kept in a folder, as its server would have
/// read it and as a page a browser shows, and none is sent.
pub(crate) struct FileTransport {
    folder: MailFolder,
}

impl FileTransport {
    /// Over `folder`, made with its list, which a browser opens before its first mail.
    pub(crate) async fn open(folder: MailFolder) -> io::Result<Self> {
        let transport = Self { folder };
        transport.turn(|turn| turn.keep(None)).await?;
        Ok(transport)
    }

    /// Do `write` in the folder, whose failure names it.
    async fn turn(
        &self,
        write: impl FnOnce(&Turn<'_>) -> io::Result<()> + Send + 'static,
    ) -> io::Result<()> {
        let folder = self.folder.clone();
        let written = tokio::task::spawn_blocking(move || {
            let written = folder.turn().and_then(|turn| write(&turn));
            written.map_err(|error| io::Error::other(format!("`{}`: {error}", folder.0.display())))
        });
        written.await?
    }
}

#[async_trait]
impl<I: Instance> MailTransport<I> for FileTransport {
    async fn deliver(&self, delivery: &MailDelivery) -> Result<MailReceipt, MailError> {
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
        // As the `.eml` says it, whoever it goes to.
        let mail = delivery.as_written();
        let (page, row) = (preview::page(mail, Some(&sent)), preview::row(mail, &sent));
        let kept = self.turn(move |turn| {
            turn.write(&format!("{name}.eml"), &written)?;
            turn.write(&format!("{name}.html"), page.as_bytes())?;
            turn.keep(Some(&row))
        });
        kept.await.map_err(MailError::unavailable)?;
        Ok(MailReceipt::new(delivery))
    }

    async fn check(&self) -> Result<(), MailError> {
        let kept = self.turn(|turn| turn.keep(None));
        kept.await.map_err(MailError::unavailable)
    }

    fn name(&self) -> &'static str {
        "file"
    }
}
