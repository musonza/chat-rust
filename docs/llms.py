# Adds the files coding agents read to the built book: a Markdown copy of every
# page, llms.txt (an index, see https://llmstxt.org), llms-full.txt (every page
# in one file) and openapi.yaml.
# Usage: python3 docs/llms.py docs/book
import os, re, shutil, sys

SITE = 'https://musonza.github.io/chat-rust/'
SUMMARY = ('Conversations, participants and messages for Laravel for Rust apps: a Rust API, JSON routes, '
           'live updates over Reverb, bots, search, attachments and unread notifications.')

# What llms.txt says about each page. Every page in SUMMARY.md needs a line.
ABOUT = {
    'introduction.md': 'what the crate does and which versions it needs',
    'getting-started/installation.md': 'add the crate, register the provider, migrate, implement `Messageable`',
    'getting-started/first-conversation.md': 'start conversations, send, read, page, react, reply and edit from Rust',
    'getting-started/api-and-live-updates.md': 'mount the JSON routes, authorize channels, set up Reverb and Echo, and a fetch helper',
    'getting-started/mobile-apps.md': 'iOS, Android, Flutter and React Native clients: tokens, channel authorization, push, catching up',
    'getting-started/coding-agents.md': 'rules and common mistakes to paste into an app\'s `AGENTS.md`',
    'getting-started/demo.md': 'run the complete example app, and which of its files shows what',
    'guides/conversations.md': 'direct and group conversations, per-member state, admins, adding and removing members',
    'guides/messages.md': 'sending, paging, unread counts, reactions, editing, unsending, deleting, flagging, moderator removal',
    'guides/replies.md': 'replying to a message, reply counts, thread pages and previews',
    'guides/attachments.md': 'sending files, signed links, limits and what is safe to show inline',
    'guides/mentions-and-pins.md': 'mentioning members, the mentions feed, pinned messages and conversations',
    'guides/search.md': 'searching messages per database, and plugging in Meilisearch, Typesense or your own engine',
    'guides/notifications.md': 'telling people about unread messages by email, SMS or Slack',
    'guides/live-updates.md': 'every channel, typing, online status and last seen, presence channels, `X-Socket-ID`',
    'guides/bots.md': 'the `Bot` trait, when a bot is addressed, and streaming replies',
    'guides/participant-details.md': 'participant ids, resolvers that check who exists and give names and avatars, snapshots, listing people who no longer exist',
    'guides/encryption.md': 'encrypting message bodies at rest, and what stays unencrypted',
    'recipes/live-inbox.md': 'a conversation list that stays current, with unread badges (React)',
    'recipes/infinite-scroll.md': 'cursor paging backwards without jumps or repeats (React)',
    'recipes/read-receipts.md': '"Seen by" from each member\'s read position (React)',
    'recipes/typing-and-presence.md': 'heartbeats, last seen and typing in the inbox and conversation (React)',
    'recipes/claude-assistant.md': 'a bot that answers with Claude, streamed word by word',
    'recipes/command-bot.md': 'a bot that answers `/roll`, `/time` and `/help`',
    'recipes/unread-email.md': 'an unread email with a preview, a template and per-user channels',
    'recipes/app-messages.md': 'system messages with structured `data`, rendered as cards',
    'recipes/moderation-queue.md': 'reports, alerts, a queue page and removing messages',
    'recipes/opensearch.md': 'a complete `MessageSearchEngine` for OpenSearch',
    'reference/configuration.md': 'every `CHAT_*` environment variable and its default',
    'reference/http-routes.md': 'every route with its inputs and rules',
    'reference/events.md': 'every event, its payload and the channel it is broadcast on',
    'reference/errors.md': 'every `ChatError` variant, its HTTP status and when it happens',
    'reference/php-package.md': 'what differs from the PHP package musonza/chat, and how to move an app across',
}


def absolute_links(text, page):
    """Points a page's relative links at the site, leaving code blocks alone."""
    def link(match):
        url = match[1]
        if re.match(r'[a-z]+:', url):
            return match[0]
        path, hash_, anchor = url.partition('#')
        target = os.path.normpath(os.path.join(os.path.dirname(page), path)) if path else page
        return f']({SITE}{target}{hash_}{anchor})'

    parts = re.split(r'(^```.*?^```$)', text, flags=re.M | re.S)
    return ''.join(p if p.startswith('```') else re.sub(r'\]\(([^)\s]+)\)', link, p) for p in parts)


def main(book):
    docs = os.path.dirname(os.path.abspath(__file__))
    src = os.path.join(docs, 'src')

    index = [
        '# musonza-chat', '', f'> {SUMMARY}', '',
        'Building an app with this crate? Start with '
        f'[Using this with a coding agent]({SITE}getting-started/coding-agents.md).', '',
        f'Every page of the site has a Markdown version: change `.html` to `.md` in its address. '
        f'[llms-full.txt]({SITE}llms-full.txt) has all of them in one file.', '',
        '## Overview', '',
    ]
    full = [f'# musonza-chat documentation\n\n> {SUMMARY}\n']
    listed = set()

    for line in open(os.path.join(src, 'SUMMARY.md'), encoding='utf-8').read().splitlines()[1:]:
        if line.startswith('# '):
            index += ['', f'#{line}', '']
        page = re.search(r'\[(.+)\]\((.+\.md)\)', line)
        if not page:
            continue
        title, path = page.groups()
        if path not in ABOUT:
            sys.exit(f'{path} has no description in docs/llms.py')
        listed.add(path)
        index.append(f'- [{title}]({SITE}{path}): {ABOUT[path]}')

        text = open(os.path.join(src, path), encoding='utf-8').read()
        full.append(f'---\n\nSource: {SITE}{path}\n\n{absolute_links(text, path).strip()}\n')
        os.makedirs(os.path.dirname(os.path.join(book, path)), exist_ok=True)
        shutil.copyfile(os.path.join(src, path), os.path.join(book, path))

    if gone := ABOUT.keys() - listed:
        sys.exit(f'docs/llms.py describes pages that are not in SUMMARY.md: {", ".join(sorted(gone))}')

    index.append(f'- [OpenAPI spec]({SITE}openapi.yaml): every route\'s inputs, responses and errors, as OpenAPI 3.1')

    # The introduction is also the site's front page.
    shutil.copyfile(os.path.join(src, 'introduction.md'), os.path.join(book, 'index.md'))
    shutil.copyfile(os.path.join(docs, '..', 'openapi.yaml'), os.path.join(book, 'openapi.yaml'))
    for name, lines in (('llms.txt', index), ('llms-full.txt', full)):
        with open(os.path.join(book, name), 'w', encoding='utf-8') as file:
            file.write('\n'.join(lines).rstrip() + '\n')
    print(f'Wrote llms.txt, llms-full.txt, openapi.yaml and {len(listed)} Markdown pages.')


main(sys.argv[1])
