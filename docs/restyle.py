#!/usr/bin/env python3
"""Gives every blog and cookbook page the shared look: run it after adding a post.

  python3 docs/restyle.py          rewrite the pages that need it
  python3 docs/restyle.py --check  exit 1 if a page needs it, change nothing

It replaces a page's own <style> with assets/blog.css and its top links with
the site bar. The text of a post is never touched. Running it twice changes
nothing.
"""
import pathlib, re, sys

DOCS = pathlib.Path(__file__).resolve().parent


def bar(up):
    return f'''<div class="site-bar"><div>
    <a class="site-brand" href="https://mentisware.com"><img src="{up}assets/mentisware-pixel-mark.svg" width="44" height="28" alt=""><span>Mentis<b>Ware</b></span></a>
    <a href="{up}index.html">Blog</a>
    <a href="https://mentisware.com/mentischat">MentisChat</a>
    <a href="https://mentisware.com/mentisdb">MentisDB</a>
    <a href="https://docs.mentisware.com">Docs</a>
    <a href="https://github.com/MentisWare">GitHub</a>
  </div></div>'''


def restyle(text, up, index):
    text = re.sub(r'\s*<style>.*?</style>', '', text, count=1, flags=re.S)
    if 'assets/blog.css' not in text:
        text = text.replace('</head>', f'  <link rel="icon" href="{up}assets/mentisware-pixel-icon.svg" type="image/svg+xml">\n  <link rel="stylesheet" href="{up}assets/blog.css">\n</head>', 1)
    text = re.sub(r'\n?\s*<nav style="margin-bottom:0\.75rem;font-size:0\.85rem;">.*?</nav>', '', text, count=1, flags=re.S)
    text = re.sub(r'<div class="site-bar">.*?</div></div>\s*', '', text, count=1, flags=re.S)
    if '<main>' not in text:
        text = re.sub(r'<body([^>]*)>\s*', r'<body\1>\n<main>\n', text, count=1)
        text = text.replace('</body>', '</main>\n</body>', 1)
    text = re.sub(r'<main>', lambda _: bar(up) + '\n<main>', text, count=1)
    text = text.replace('>MentisDB Blog</a></h1>\n    <p>Durable memory for AI agents</p>', '>MentisWare Blog</a></h1>\n    <p>Notes from building software for AI agents</p>')
    return posts(text) if index else text


def posts(text):
    """The list of posts: a logo per product, and buttons that filter."""
    def one(match):
        body = match.group(2)
        if 'post-logo' in body:
            return match.group(0)
        link = re.search(r'href="([^"]+)"', body)
        chat = bool(link) and 'mentischat' in link.group(1)
        kind = 'chat' if chat else 'db'
        logo = 'mentischat' if chat else 'mentisdb'
        return f'<article data-about="{kind}">\n    <img class="post-logo" src="assets/{logo}-pixel-mark.svg" alt="{"MentisChat" if chat else "MentisDB"}">{body}</article>'
    if 'class="posts"' not in text:
        text = re.sub(r'<header>.*?</header>', '''<header class="blog-hero">
    <h1>MentisWare Blog</h1>
    <p>Releases, lessons and how things work inside MentisChat and MentisDB.</p>
    <div class="filters" role="group" aria-label="Show posts about">
      <button type="button" data-show="" aria-pressed="true">All</button>
      <button type="button" data-show="chat" aria-pressed="false">MentisChat</button>
      <button type="button" data-show="db" aria-pressed="false">MentisDB</button>
    </div>
  </header>

  <div class="posts">''', text, count=1, flags=re.S)
        cut = text.rindex('</article>') + len('</article>')
        text = text[:cut] + '\n  </div>' + text[cut:]
        text = text.replace('</main>', '''</main>
<script>
  document.querySelectorAll('[data-show]').forEach(button => button.addEventListener('click', () => {
    document.querySelectorAll('[data-show]').forEach(other => other.setAttribute('aria-pressed', String(other === button)));
    document.querySelectorAll('.posts article').forEach(post => { post.hidden = button.dataset.show !== '' && post.dataset.about !== button.dataset.show; });
  }));
</script>''', 1)
    return re.sub(r'<article( data-about="\w+")?>(.*?)</article>', one, text, flags=re.S)


def main():
    check, stale = '--check' in sys.argv, []
    for page in sorted([*DOCS.glob('*.html'), *(DOCS / 'cookbook').glob('*.html')]):
        old = page.read_text()
        new = restyle(old, '../' if page.parent != DOCS else '', page == DOCS / 'index.html')
        if new != old:
            stale.append(page.relative_to(DOCS))
            if not check:
                page.write_text(new)
    print(f'{len(stale)} page(s) ' + ('need restyling' if check else 'restyled'), *stale[:5] if check else [])
    return 1 if check and stale else 0


if __name__ == '__main__':
    sys.exit(main())
