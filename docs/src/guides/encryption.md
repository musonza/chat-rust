# Encryption at rest

Set `CHAT_ENCRYPT_MESSAGES=true` to encrypt message bodies at rest with the app's `APP_KEY` (default off). New messages are encrypted before they are stored, and an `is_encrypted` column records which ones are, so messages stored before you turned it on stay readable.

Everything the crate returns (`send`, `messages_for`, the HTTP routes) carries plain text in `body`. A message you load with your own query still holds ciphertext; call `message.decrypt()?` (or `Message::decrypt_all(&mut page)?`) once on it.

Only `body` is encrypted. Message `data`, conversation names and data, reactions and flag reasons are stored as sent.

Broadcasts normally go through the queue, which would put each message's plain text in the jobs table. With encryption on, `MessageSent` and `MessageEdited` are published to the broadcast connection straight away instead. If that publish fails (say Reverb is down), the error is reported and the send still succeeds; clients see the message when they next load the conversation.

The app refuses to boot with encryption on and no usable `APP_KEY`. Keys listed in `APP_PREVIOUS_KEYS` still decrypt older messages after a key rotation, but losing every key that encrypted a message makes it unreadable.
