# Checks the built book for relative links and #anchors that lead nowhere.
# Usage: python3 docs/check-links.py docs/book
import os, re, sys
root = sys.argv[1]
ids = {}
pages = []
for d, _, fs in os.walk(root):
    for f in fs:
        if f.endswith('.html'):
            p = os.path.join(d, f); pages.append(p)
            ids[os.path.normpath(p)] = set(re.findall(r'id="([^"]+)"', open(p).read()))
bad = 0
for p in pages:
    if p.endswith(('print.html', '404.html', 'toc.html')): continue
    html = open(p).read()
    main = html[html.find('<main>'):html.find('</main>')]
    for href in re.findall(r'href="([^"]+)"', main):
        if href.startswith(('http', 'mailto:')): continue
        path, _, frag = href.partition('#')
        target = os.path.normpath(os.path.join(os.path.dirname(p), path)) if path else os.path.normpath(p)
        if not os.path.exists(target):
            print('MISSING', p, href); bad += 1
        elif frag and frag not in ids.get(target, set()):
            print('ANCHOR', p, href); bad += 1
if bad:
    sys.exit(f'{bad} broken links')
print('All links resolve.')
