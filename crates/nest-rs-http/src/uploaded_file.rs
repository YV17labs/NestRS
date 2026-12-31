//! [`UploadedFile`]: the file an `#[upload]` declares, held to its size and its
//! types as it is read.

use std::pin::Pin;
use std::task::{Context, Poll, ready};
use std::{fmt, io, mem};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use nest_rs_core::__private::{SIGNATURE_LEN, file_too_large, file_type};
use nest_rs_core::FileDeclaration;
use nest_rs_pipes::__private::PipeError;
use serde::de::DeserializeOwned;
use validator::Validate;

use crate::body::Collected;
use crate::capped::RAISE;
use crate::error::{BodyError, FormError, HttpError, MultipartError, Result};
use crate::form::decoded;
use crate::multipart::{Multipart, PartStream, READ_AHEAD, unreadable};
use crate::opaque::Opaque;
use crate::pipe::pipe_error;
use crate::request::{FromRequest as _, Request, RequestBody};

/// The file a route receives, as the `#[file(…)]` of its
/// [`#[upload]`](macro@crate::upload) declares it: a stream of its bytes, ready
/// for an object store's streamed upload.
///
/// Its type was read off its first bytes, and is one the declaration accepts.
/// Its size is counted as it is read, never held in memory: the stream fails at
/// the first byte past `max_bytes`, and where another part follows the file, so
/// one that ended gave the whole file. **An error is no end**: a loop on
/// `while let Some(Ok(chunk))` keeps a file cut short. A handler answering the
/// stream's error, through [`opaque`](Opaque::opaque) or `anyhow`, answers its
/// client the `413` or `400` it is owed.
pub struct UploadedFile {
    file: FileDeclaration,
    content_type: &'static str,
    file_name: Option<String>,
    /// The form, until the file is read whole or failed.
    form: Option<Multipart>,
    /// The file's part, until its end.
    part: Option<PartStream>,
    /// The bytes its type was read off, until they are handed over.
    head: Bytes,
    /// How many of its bytes were taken off the body.
    read: usize,
}

impl UploadedFile {
    /// The type its bytes show, never the one the client wrote: what to store it
    /// under.
    pub fn content_type(&self) -> &'static str {
        self.content_type
    }

    /// The name the client gave the file, as it sent it: something to show, never
    /// a path or a key to write to.
    pub fn file_name(&self) -> Option<&str> {
        self.file_name.as_deref()
    }

    /// The whole file, buffered.
    pub async fn bytes(mut self) -> Result<Bytes> {
        let mut read = Collected::default();
        while let Some(chunk) = self.next().await {
            read.push(chunk.opaque()?);
        }
        Ok(read.into_bytes())
    }

    fn poll_chunk(&mut self, cx: &mut Context<'_>) -> Poll<Option<io::Result<Bytes>>> {
        let Some(form) = &mut self.form else {
            return Poll::Ready(None);
        };
        let mut chunk = mem::take(&mut self.head);
        if chunk.is_empty()
            && let Some(part) = &mut self.part
        {
            let raise = raise(self.file, self.read);
            match ready!(RAISE.sync_scope(raise, || part.poll_next_unpin(cx))) {
                Some(next) => {
                    chunk = next?;
                    self.read += chunk.len();
                }
                None => self.part = None,
            }
        }
        if self.read > self.file.max_bytes() {
            return Poll::Ready(Some(Err(refused(MultipartError::File(file_too_large(
                &self.file,
            ))))));
        }
        if !chunk.is_empty() {
            return Poll::Ready(Some(Ok(chunk)));
        }
        // What follows the file is held to the cap, the file aside.
        let next = RAISE.sync_scope(self.read, || form.poll_next_part(cx));
        match ready!(next).map_err(unreadable)? {
            None => Poll::Ready(None),
            Some(_) => Poll::Ready(Some(Err(refused(MultipartError::Malformed(
                "a part follows the file, which is the form's last".into(),
            ))))),
        }
    }
}

impl Stream for UploadedFile {
    type Item = io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let polled = ready!(self.poll_chunk(cx));
        if !matches!(polled, Some(Ok(_))) {
            self.part = None;
            self.form = None;
        }
        Poll::Ready(polled)
    }
}

impl fmt::Debug for UploadedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadedFile")
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

/// How far past its cap the body may be read with `read` bytes of `file` taken
/// off it: by those, and by what the parser reads ahead of them, twice since it
/// keeps what it could not answer yet.
fn raise(file: FileDeclaration, read: usize) -> usize {
    read.saturating_add(2 * READ_AHEAD).min(file.max_bytes())
}

fn refused(refusal: MultipartError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, refusal)
}

/// The form an `#[upload]` declares: `T`, its text fields, decoded and held to
/// their rules, then `file` where one was sent, its type read. The file is the
/// first part under its name, and `T` names it as a text, since its schema does.
pub async fn read_upload<T: DeserializeOwned + Validate>(
    req: &Request,
    body: &mut RequestBody,
    file: FileDeclaration,
) -> Result<(T, Option<UploadedFile>)> {
    RAISE
        .scope(raise(file, 0), async {
            let mut form = Multipart::from_request(req, body).await?;
            let mut texts = vec![(file.part().to_owned(), String::new())];
            let mut texts_len = 0;
            let mut sent = None;
            while let Some(part) = form.next_field().await? {
                let name = part.name().unwrap_or_default().to_owned();
                let file_name = part.file_name().map(str::to_owned);
                if name == file.part() {
                    let mut part = part.into_byte_stream();
                    let mut head = Collected::default();
                    while head.len() < SIGNATURE_LEN
                        && let Some(chunk) = part.next().await
                    {
                        head.push(chunk.opaque()?);
                    }
                    let head = head.into_bytes();
                    // A browser sends a file input left empty as a nameless empty part.
                    if head.is_empty() && file_name.as_deref().is_none_or(str::is_empty) {
                        continue;
                    }
                    sent = Some((part, head, file_name));
                    break;
                }
                if file_name.is_some() {
                    return Err(
                        MultipartError::Malformed("a file the form does not take".into()).into(),
                    );
                }
                let value = part.text().await?;
                texts_len += name.len() + value.len();
                let limit = crate::current_body_limit();
                if texts_len > limit {
                    return Err(BodyError::TooLarge { limit }.into());
                }
                texts.push((name, value));
            }
            let text = form_urlencoded::Serializer::new(String::new())
                .extend_pairs(&texts)
                .finish();
            let fields: T = decoded(text.as_bytes()).map_err(|text| match &text {
                FormError::Malformed(report)
                    if sent.is_some() && report.to_string() == "missing" =>
                {
                    MultipartError::FileFirst {
                        text,
                        part: file.part(),
                    }
                    .into()
                }
                _ => HttpError::from(text),
            })?;
            fields
                .validate()
                .map_err(|refused| pipe_error(&PipeError::from(refused)))?;
            let Some((part, head, file_name)) = sent else {
                return Ok((fields, None));
            };
            let uploaded = UploadedFile {
                file,
                content_type: file_type(&file, &head)?,
                file_name,
                form: Some(form),
                part: Some(part),
                read: head.len(),
                head,
            };
            Ok((fields, Some(uploaded)))
        })
        .await
}

/// The refusal of a form without the file `file` declares.
pub fn missing_file(file: FileDeclaration) -> HttpError {
    MultipartError::Missing(file.part()).into()
}
