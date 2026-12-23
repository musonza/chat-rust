#!/usr/bin/env python3
"""Opens every link and picture of the pages people land on first, signed out.

    python3 scripts/check-public-links.py                  after publishing
    python3 scripts/check-public-links.py --before-publish leaves out crates.io
                                                           and docs.rs pages

Relative links are opened on GitHub, where crates.io points them too. For
pages of the docs site it also checks that the #anchor exists. Only useful
once the repository is public and the docs site is on. It can't tell whether
private vulnerability reporting is on: that link leads to a sign-in page.
"""

import concurrent.futures
import re
import sys
import urllib.error
import urllib.request

REPOSITORY = 'https://github.com/musonza/chat-rust'
PAGES = ['README.md', 'CHANGELOG.md', 'SECURITY.md', 'CONTRIBUTING.md', 'Cargo.toml']
NOT_YET = ('https://crates.io/crates/musonza-chat', 'https://docs.rs/musonza-chat')

links = {f'{REPOSITORY}/security/advisories/new': {'SECURITY.md'}}
links['https://musonza.github.io/chat-rust/openapi.yaml'] = {'the docs site'}
for page in PAGES:
    try:
        text = open(page, encoding='utf-8').read()
    except FileNotFoundError:
        continue
    found = re.findall(r'\]\(([^)\s]+)\)', text) + re.findall(r'"(https?://[^"]+)"', text)
    for link in found:
        if link.startswith('#') or link.startswith('mailto:'):
            continue
        if not link.startswith('http'):
            link = f'{REPOSITORY}/{"raw" if link.endswith(".png") else "blob"}/main/{link}'
        links.setdefault(link, set()).add(page)


def problem(link):
    address, _, anchor = link.partition('#')
    request = urllib.request.Request(address, headers={'User-Agent': 'link-check', 'Accept': 'text/html,*/*'})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            body = response.read().decode('utf-8', 'replace')
    except urllib.error.HTTPError as error:
        return f'HTTP {error.code}'
    except OSError as error:
        return str(error)
    if anchor and 'musonza.github.io' in address and f'id="{anchor}"' not in body:
        return f'no #{anchor} on the page'
    return None


if '--before-publish' in sys.argv:
    links = {link: pages for link, pages in links.items() if not link.startswith(NOT_YET)}

failed = 0
with concurrent.futures.ThreadPoolExecutor(8) as pool:
    for (link, pages), wrong in zip(links.items(), pool.map(problem, links)):
        if wrong:
            failed += 1
            print(f'{link} ({", ".join(sorted(pages))}): {wrong}')

print(f'{len(links) - failed} of {len(links)} links open.')
sys.exit(1 if failed else 0)
