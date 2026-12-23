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
- Someone who leaves or is removed gets no more live updates, because the
  conversation moves to new channels that they can't join. This depends on
  removing them with the package's methods or routes. Code that deletes
  their row, `participants::anonymize`, and ending their session don't move
  it, so a page they still have open goes on listening. Remove them from
  their groups first.
