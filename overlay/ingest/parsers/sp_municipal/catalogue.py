"""Discover enacted acts in the Prefeitura's paginated search index."""
from collections.abc import Callable, Iterator
from datetime import date, timedelta
from html import unescape
from html.parser import HTMLParser
import re
from urllib.parse import urlencode, urljoin, urlsplit

from overlay.ingest.core.runner import IncompleteInventoryError

# Search pages only expose the first 10,000 matches, including their count.
SEARCH_LIMIT = 10_000
TYPES = ("LEI", "LEI ORGÂNICA", "LEI COMPLEMENTAR", "DECRETO", "DECRETO LEI", "EMENDA")


class SearchPage(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.count: int | None = None
        self.acts: list[str] = []
        self.next_link = ""
        self.in_count = False
        self.in_row = False
        self.in_next = False
        self.has_results = False

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        classes = (attrs.get("class") or "").split()
        if tag == "strong" and attrs.get("id") == "number-results":
            self.in_count = True
        elif tag == "div" and attrs.get("id") == "resultados":
            self.has_results = True
        elif tag == "div" and "bx-resultado" in classes:
            self.in_row = True
        elif tag == "li" and "pag-prox" in classes:
            self.in_next = True
        elif tag == "a":
            href = attrs.get("href") or ""
            if self.in_row and href.startswith("/leis/"):
                self.acts.append(href)
                self.in_row = False
            elif self.in_next:
                self.next_link = href

    def handle_endtag(self, tag):
        if tag == "strong":
            self.in_count = False
        elif tag == "li":
            self.in_next = False
        elif tag == "div":
            self.in_row = False

    def handle_data(self, data):
        if self.in_count and data.strip():
            number = re.fullmatch(r"(?:[\d.]+\s*-\s*[\d.]+\s+de\s+)?([\d.]+)", data.strip())
            if number:
                self.count = int(number.group(1).replace(".", ""))


def _page(url: str, fetch: Callable[[str], bytes]) -> SearchPage:
    html = fetch(url).decode("utf-8")
    page = SearchPage()
    page.feed(html)
    page.close()
    if page.count is None or not page.has_results or "</html>" not in html.lower():
        raise IncompleteInventoryError(f"Incomplete Prefeitura search page {url}")
    return page


def _query(base: str, start: date, end: date) -> str:
    def format_date(day: date) -> str:
        return f"{day.day:02d}/{day.month:02d}/{day.year:04d}"

    return base + "?" + urlencode({
        "ano-inicial": format_date(start), "ano-final": format_date(end), "tipo[]": TYPES,
    }, doseq=True)


def act_urls(base: str, start: date, end: date, fetch: Callable[[str], bytes]) -> Iterator[str]:
    url = _query(base, start, end)
    page = _page(url, fetch)
    total = page.count
    if total >= SEARCH_LIMIT:
        if start == end:
            raise IncompleteInventoryError(f"Prefeitura result limit reached on {start}")
        midpoint = start + (end - start) // 2
        yield from act_urls(base, start, midpoint, fetch)
        yield from act_urls(base, midpoint + timedelta(days=1), end, fetch)
        return

    seen_pages = {url}
    links = {}
    while True:
        if page.count != total:
            raise IncompleteInventoryError(f"Prefeitura result count changed while reading {url}")
        links.update(dict.fromkeys(urljoin(base, act) for act in page.acts))
        if not page.next_link:
            break
        url = urljoin(url, page.next_link)
        if urlsplit(url).netloc != urlsplit(base).netloc or url in seen_pages:
            raise IncompleteInventoryError(f"Invalid Prefeitura pagination link {url}")
        seen_pages.add(url)
        page = _page(url, fetch)
    if len(links) != total:
        raise IncompleteInventoryError(f"Prefeitura reports {total} acts but listed {len(links)} at {url}")
    yield from links


def consolidated_url(act: str, html: bytes) -> str | None:
    # The original and consolidated texts are distinct publications. Follow
    # only the edition of this act, never a consolidation cited in its text.
    slug = urlsplit(act).path.rstrip("/").split("/")[-1]
    path = re.compile(rf"^(?:/leis)?/{re.escape(slug)}/consolidado/?$")
    for href in re.findall(r"""<a\b[^>]*?\bhref\s*=\s*["']([^"']+)["']""", html.decode("utf-8", "replace"), re.I):
        link = urljoin(act, unescape(href))
        if urlsplit(link).netloc == urlsplit(act).netloc and path.fullmatch(urlsplit(link).path):
            return link
    return None
