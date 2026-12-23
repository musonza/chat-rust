# Security policy

## Reporting a vulnerability

Please report security problems privately, not in a public issue. Use
GitHub's [private vulnerability reporting](https://github.com/musonza/chat-rust/security/advisories/new)
for this repository.

Include what you found, how to reproduce it, and which version you used.
You should hear back within a week. Once a fix is released, the advisory is
published with credit to you unless you'd rather stay anonymous.

## Supported versions

Only the latest 0.x minor version gets security fixes.

## Things to know when deploying

- The HTTP routes check that the logged-in user is a member of the
  conversation. They check that the people a user adds exist only when the
  app registers a resolver for their kind, and by default users can add
  anyone of their own kind. Register resolvers, narrow that with `addable`
  rules, and rate-limit starting conversations if it matters for your app.
- With `CHAT_ENCRYPT_MESSAGES` on, only message bodies are encrypted.
  Message `data`, conversation names and data, reactions and flag reasons
  are stored as sent.
- Someone who leaves, is removed or is anonymized
  (`participants::anonymize`) gets nothing that is sent afterwards, because
  the conversation moves to new channels that they can't join. This depends
  on doing it with the package's methods, routes or commands. Code of your
  own that deletes or changes their row doesn't move the conversation, and
  neither does ending their session, so a page they still have open goes on
  listening.
- A message sent while they were a member can still arrive on a channel they
  hold after they left, if its broadcast waited in a queue.
- People who are added don't get what was sent before, unless
  `CHAT_NEW_MEMBERS_SEE_HISTORY` is on. Events about older messages, such as
  an edit or a reaction, still tell them the ids, but not the text.
