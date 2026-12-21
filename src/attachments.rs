//! Files sent with messages: what a sender attaches, and how it is stored.

use laravel::http::UploadedFile;
use laravel::storage::{self, Bytes, Disk};

use crate::models::attachment::INLINE_IMAGES;
use crate::{ChatConfig, ChatError};

/// The most files one message can carry.
pub const MAX_ATTACHMENTS: usize = 10;

/// A file to send with a message, through
/// [`OutgoingMessage::attach`](crate::OutgoingMessage::attach). It is copied
/// to `CHAT_ATTACHMENTS_DISK` (the default disk when unset) when the message
/// is sent.
#[derive(Clone, Debug)]
pub struct NewAttachment {
    source: Source,
    name: String,
    mime_type: Option<String>,
}

#[derive(Clone, Debug)]
enum Source {
    Upload(UploadedFile),
    Bytes(Bytes),
}

/// An attachment written to its disk, waiting for its row.
pub(crate) struct StoredFile {
    pub disk: String,
    pub path: String,
    pub name: String,
    pub mime_type: Option<String>,
    pub size: i64,
    pub is_image: bool,
}

impl NewAttachment {
    /// A file uploaded with a `multipart/form-data` request. Its type is
    /// found by reading it, falling back to what the browser said.
    pub fn upload(file: &UploadedFile) -> Self {
        Self {
            name: file.client_name().to_owned(),
            mime_type: file
                .content_type()
                .or(file.client_content_type())
                .map(str::to_owned),
            source: Source::Upload(file.clone()),
        }
    }

    /// A file the application made or fetched itself, such as a bot's chart.
    pub fn bytes(contents: impl Into<Bytes>, name: impl Into<String>) -> Self {
        let contents = contents.into();

        Self {
            mime_type: image_format(&contents).map(|format| image_mime(format).to_owned()),
            source: Source::Bytes(contents),
            name: name.into(),
        }
    }

    /// Sets the type the file claims to be. An image is still only shown
    /// inline when its contents are one.
    pub fn mime_type(mut self, mime_type: impl Into<String>) -> Self {
        self.mime_type = Some(mime_type.into());
        self
    }

    /// The file's name as the sender gave it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The size in bytes.
    pub fn size(&self) -> u64 {
        match &self.source {
            Source::Upload(file) => file.size(),
            Source::Bytes(bytes) => bytes.len() as u64,
        }
    }

    /// The image format read from the contents, when it is one shown inline.
    fn image_format(&self) -> Option<&'static str> {
        match &self.source {
            Source::Upload(file) => file
                .extension()
                .and_then(|found| INLINE_IMAGES.iter().find(|image| **image == found))
                .copied(),
            Source::Bytes(bytes) => image_format(bytes),
        }
    }

    /// Writes the file to `disk` under `directory`, with a random name.
    async fn store(
        &self,
        disk_name: &str,
        disk: &Disk,
        directory: &str,
    ) -> laravel::Result<StoredFile> {
        let format = self.image_format();
        let mut file_name = laravel::str::random(40);
        if let Some(format) = format {
            file_name.push('.');
            file_name.push_str(format);
        }

        let path = match &self.source {
            Source::Upload(file) => disk.put_file_as(directory, file, &file_name).await?,
            Source::Bytes(bytes) => {
                let path = format!("{directory}/{file_name}");
                disk.put(&path, bytes.clone()).await?;
                path
            }
        };

        // An image's type comes from its contents, never from the claim.
        let mime_type = match format {
            Some(format) => Some(image_mime(format).to_owned()),
            None => self.mime_type.clone(),
        };

        Ok(StoredFile {
            disk: disk_name.to_owned(),
            path,
            name: clean_name(&self.name),
            mime_type: mime_type.map(|mime| mime.chars().take(100).collect()),
            size: self.size() as i64,
            is_image: format.is_some(),
        })
    }
}

/// Checks the files against the configured limits before anything is written.
pub(crate) fn check(attachments: &[NewAttachment]) -> laravel::Result<()> {
    if attachments.len() > MAX_ATTACHMENTS {
        return Err(ChatError::TooManyAttachments(MAX_ATTACHMENTS).into());
    }

    let max_kb = laravel::config()
        .get::<ChatConfig>()
        .map_or(10_240, |config| config.attachment_max_kb);

    if max_kb > 0
        && attachments
            .iter()
            .any(|file| file.size() > max_kb.saturating_mul(1024))
    {
        return Err(ChatError::AttachmentTooLarge(max_kb).into());
    }

    Ok(())
}

/// Writes every file for a message in `conversation_id`. If one write
/// fails, the files already written are deleted again.
pub(crate) async fn store_all(
    conversation_id: i64,
    attachments: &[NewAttachment],
) -> laravel::Result<Vec<StoredFile>> {
    if attachments.is_empty() {
        return Ok(Vec::new());
    }

    let configured = laravel::config()
        .get::<ChatConfig>()
        .map(|config| config.attachments_disk.trim().to_owned())
        .unwrap_or_default();
    let (disk_name, disk) = if configured.is_empty() {
        let name = laravel::config().filesystems.default.clone();
        let disk = storage::disk(&name)?;
        (name, disk)
    } else {
        let disk = storage::disk(&configured)?;
        (configured, disk)
    };

    let directory = format!("chat/{conversation_id}");
    let mut stored = Vec::with_capacity(attachments.len());

    for attachment in attachments {
        match attachment.store(&disk_name, &disk, &directory).await {
            Ok(file) => stored.push(file),
            Err(error) => {
                remove(&stored).await;
                return Err(error);
            }
        }
    }

    Ok(stored)
}

/// Deletes files written for a message that wasn't saved.
pub(crate) async fn remove(files: &[StoredFile]) {
    for file in files {
        let deleted = match storage::disk(&file.disk) {
            Ok(disk) => disk.delete(&file.path).await,
            Err(error) => Err(error),
        };

        if let Err(error) = deleted {
            laravel::report(error);
        }
    }
}

/// The name to keep: the last path segment, without control characters,
/// at most 255 characters, and never empty.
fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = last.chars().filter(|c| !c.is_control()).take(255).collect();
    let cleaned = cleaned.trim();

    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "file".to_owned()
    } else {
        cleaned.to_owned()
    }
}

/// Reads an inline image format from the first bytes of a file.
fn image_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn image_mime(format: &str) -> &'static str {
    match format {
        "jpg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        _ => "image/webp",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_paths_and_control_characters() {
        assert_eq!(clean_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_name("C:\\Users\\a\\photo.png"), "photo.png");
        assert_eq!(clean_name("re\u{0}port\n.pdf"), "report.pdf");
        assert_eq!(clean_name(".."), "file");
        assert_eq!(clean_name(""), "file");
    }

    #[test]
    fn image_formats_come_from_the_contents() {
        assert_eq!(image_format(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(image_format(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(image_format(b"GIF89a..."), Some("gif"));
        assert_eq!(image_format(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(image_format(b"<svg xmlns=..."), None);
        assert_eq!(image_format(b"<html>"), None);
    }
}
