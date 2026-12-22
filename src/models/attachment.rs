use laravel::model::model;
use std::collections::HashMap;

use laravel::storage::{self, Disk};
use laravel::time::{Timestamp, ToSpan};

use crate::ChatConfig;
use crate::tables::with_table_name;

macro_rules! attachment {
    ($table:tt) => {
        /// A file sent with a message, kept on a storage disk. Clients get it
        /// through a signed, expiring link from [`url`](Self::url), or through the
        /// members-only download route.
        #[model(table = $table)]
        pub struct Attachment {
            /// The attachment's id.
            pub id: i64,
            /// The message the file was sent with.
            pub message_id: i64,
            /// The storage disk the file is on. Not sent to clients.
            #[serde(skip)]
            pub disk: String,
            /// The file's path on [`disk`](Self::disk). Not sent to clients.
            #[serde(skip)]
            pub path: String,
            /// The file name from the sender's device. Show it, but never use it as
            /// a path.
            pub name: String,
            /// The type found by reading the file, or else the one the sender's
            /// device claimed.
            pub mime_type: Option<String>,
            /// The size in bytes.
            pub size: i64,
            /// Whether the file's contents are a JPEG, PNG, GIF or WebP image.
            #[default]
            pub is_image: bool,
            /// When the file was sent.
            pub created_at: Timestamp,
            /// When the row last changed.
            pub updated_at: Timestamp,
        }
    };
}
with_table_name!("attachments", attachment);

/// The image formats shown inline, found by reading the file. SVG isn't
/// one, since an SVG can carry scripts.
pub(crate) const INLINE_IMAGES: [&str; 4] = ["jpg", "png", "gif", "webp"];

impl Attachment {
    /// The disk the file is on.
    pub fn storage_disk(&self) -> laravel::Result<Disk> {
        storage::disk(&self.disk)
    }

    /// A signed link to the file that works for `CHAT_ATTACHMENT_URL_MINUTES`.
    /// Images open in the browser; every other file downloads, so an
    /// uploaded HTML page or SVG can't run on the app's domain.
    pub async fn url(&self) -> laravel::Result<String> {
        let minutes = laravel::config()
            .get::<ChatConfig>()
            .map_or(30, |config| config.attachment_url_minutes.max(1));

        self.response()?
            .temporary_url((minutes as i64).minutes())
            .await
    }

    /// A response that sends the file: inline for images, as a download
    /// otherwise, named after [`name`](Self::name).
    pub fn response(&self) -> laravel::Result<storage::FileResponse> {
        let disk = self.storage_disk()?;

        if self.is_image {
            let response = disk.response(&self.path)?.name(&self.name);

            Ok(match &self.mime_type {
                Some(mime) => response.content_type(mime),
                None => response,
            })
        } else {
            Ok(disk
                .download(&self.path)?
                .name(&self.name)
                .content_type("application/octet-stream"))
        }
    }

    /// The attachments of a page of messages in one query, keyed by message
    /// id, each list in the order the files were sent.
    pub async fn for_messages(
        message_ids: &[i64],
    ) -> laravel::Result<HashMap<i64, Vec<Attachment>>> {
        if message_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let attachments = Attachment::query()
            .filter(Attachment::message_id.is_in(message_ids.to_vec()))
            .order_by(Attachment::id)
            .get()
            .await?;

        let mut grouped: HashMap<i64, Vec<Attachment>> = HashMap::new();
        for attachment in attachments {
            grouped
                .entry(attachment.message_id)
                .or_default()
                .push(attachment);
        }

        Ok(grouped)
    }

    /// Deletes the files from their disks, reporting rather than returning
    /// failures, since the rows are already gone.
    pub(crate) async fn delete_files(attachments: &[Attachment]) {
        for attachment in attachments {
            let deleted = match attachment.storage_disk() {
                Ok(disk) => disk.delete(&attachment.path).await,
                Err(error) => Err(error),
            };

            if let Err(error) = deleted {
                laravel::report(error);
            }
        }
    }
}
