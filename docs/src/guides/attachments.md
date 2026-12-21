# Attachments

Send files with a message, from an upload or from bytes your app made.

```rust
use musonza_chat::NewAttachment;

// In a handler, from a multipart upload
team.send(&alice, OutgoingMessage::text("The plan").attach(NewAttachment::upload(&file))).await?;

// Or bytes the app made itself, such as a bot's chart
team.send(&bot, OutgoingMessage::text("").kind("image").attach(NewAttachment::bytes(png, "chart.png"))).await?;

for file in message.attachments().await? {
    let link = file.url().await?; // signed, expires after CHAT_ATTACHMENT_URL_MINUTES
}
```

Files are written with the framework's storage to `CHAT_ATTACHMENTS_DISK` (the default disk when unset), under `chat/{conversation_id}/` with random names, and reached through signed links that expire (`CHAT_ATTACHMENT_URL_MINUTES`, default 30). Keep the disk private: the default `local` disk is, and signs its links with `APP_KEY`; an S3 disk gives presigned links. A message with files may have an empty body, carries at most 10 files, and each file can be at most `CHAT_ATTACHMENT_MAX_KB` (default 10240; `0` turns the package's limit off, leaving the app's upload limit).

Whether a file is an image is read from its contents, not its name or claimed type. JPEG, PNG, GIF and WebP images open in the browser; every other file, SVG included, downloads as `application/octet-stream`, so an uploaded page can't run on your domain. File names are kept for display only, as the last path segment without control or text-direction characters (which can make `exe.pdf` read as `fdp.exe`), at most 255 characters with the extension kept. A claimed type is kept only as a bare `type/subtype`. Unsending a message deletes its files. Attachments aren't encrypted by `CHAT_ENCRYPT_MESSAGES`; use an encrypted bucket if you need that.

Over HTTP, send the message as `multipart/form-data` with `files[]`. See [HTTP routes](../reference/http-routes.md).
