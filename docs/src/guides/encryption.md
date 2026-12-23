# Encryption at rest

Set `CHAT_ENCRYPT_MESSAGES=true` to encrypt message bodies at rest with the app's `APP_KEY` (default off). New messages are encrypted before they are stored, and an `is_encrypted` column records which ones are, so messages stored before you turned it on stay readable.

Everything the crate returns (`send`, `messages_for`, the HTTP routes) carries plain text in `body`. A message you load with your own query still holds ciphertext; call `message.decrypt()?` (or `Message::decrypt_all(&mut page)?`) once on it.

Only `body` is encrypted. Message `data`, conversation names and data, reactions and flag reasons are stored as sent.

A broadcast that goes to the queue, because you gave broadcasts one or because Reverb is down, would put a message's plain text in the jobs table. With encryption on, `MessageSent` never does: it is only ever published straight to the broadcast connection. If that fails, the error is reported and the send still succeeds; clients see the message when they next load the conversation. `MessageEdited` carries no text.

New Laravel for Rust apps start with `BROADCAST_CONNECTION=log`, which writes every broadcast to the app's log. With encryption on, new messages and bots' streamed replies are left out of it. Other events are still logged, with ids rather than message text.

The app refuses to boot with encryption on and no usable `APP_KEY`. Keys listed in `APP_PREVIOUS_KEYS` still decrypt older messages after a key rotation, but losing every key that encrypted a message makes it unreadable.
