"""Discover enacted acts in the Prefeitura's paginated search index."""
from collections.abc import Callable, Iterator
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from datetime import date, timedelta
import hashlib
from html import unescape
from html.parser import HTMLParser
import re
from urllib.parse import urlencode, urljoin, urlsplit

from overlay.ingest.core.runner import IncompleteInventoryError

# Search pages only expose the first 10,000 matches, including their count.
SEARCH_LIMIT = 10_000
TYPES = ("LEI", "LEI ORGÂNICA", "LEI COMPLEMENTAR", "DECRETO", "DECRETO LEI", "EMENDA")


@dataclass(frozen=True)
class Entry:
    url: str
    title: str
    digest: str


class SearchPage(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.count: int | None = None
        self.first = 0
        self.last = 0
        self.digest = ""
        self.acts: list[tuple[str, str]] = []
        self.current_title = ""
        self.current_act = ""
        self.in_description = False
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
        elif tag == "p" and self.current_act:
            self.in_description = True
        elif tag == "a":
            href = attrs.get("href") or ""
            if self.in_row and href.startswith("/leis/"):
                self.current_act = href
                self.current_title = ""
                self.in_row = False
            elif self.in_next:
                self.next_link = href

    def handle_endtag(self, tag):
        if tag == "a":
            if self.current_act:
                self.acts.append((self.current_act, " ".join(self.current_title.split())))
            self.current_act = ""
            self.in_description = False
        elif tag == "strong":
            self.in_count = False
        elif tag == "li":
            self.in_next = False
        elif tag == "div":
            self.in_row = False

    def handle_data(self, data):
        if self.current_act and not self.in_description:
            self.current_title += data
        if self.in_count and data.strip():
            number = re.fullmatch(r"(?:([\d.]+)\s*-\s*([\d.]+)\s+de\s+)?([\d.]+)", data.strip())
            if number:
                self.count = int(number.group(3).replace(".", ""))
                self.first = int((number.group(1) or "1").replace(".", ""))
                self.last = int((number.group(2) or number.group(3)).replace(".", ""))


def _page(url: str, fetch: Callable[[str], bytes]) -> SearchPage:
    raw = fetch(url)
    html = raw.decode("utf-8")
    page = SearchPage()
    page.digest = hashlib.sha256(raw).hexdigest()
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


def entries(base: str, start: date, end: date, fetch: Callable[[str], bytes]) -> Iterator[Entry]:
    url = _query(base, start, end)
    page = _page(url, fetch)
    total = page.count
    if total >= SEARCH_LIMIT:
        if start == end:
            raise IncompleteInventoryError(f"Prefeitura result limit reached on {start}")
        midpoint = start + (end - start) // 2
        yield from entries(base, start, midpoint, fetch)
        yield from entries(base, midpoint + timedelta(days=1), end, fetch)
        return

    rows = []
    previous_pages = set()

    def collect(current: SearchPage) -> None:
        if current.count != total:
            raise IncompleteInventoryError(f"Prefeitura result count changed while reading {url}")
        page_paths = set()
        for path, title in current.acts:
            if path in previous_pages:
                raise IncompleteInventoryError(f"Prefeitura repeated {path} across result pages at {url}")
            # A page can contain two publisher rows with the same permalink.
            # Both count toward its denominator; the store deduplicates IDs.
            page_paths.add(path)
            rows.append(Entry(urljoin(base, path), title, current.digest))
        previous_pages.update(page_paths)

    collect(page)
    next_url = urljoin(url, page.next_link)
    next_path = urlsplit(next_url)
    if (page.first == 1 and page.last == 100 and next_path.path == "/busca/pg/2"
            and next_path.netloc == urlsplit(base).netloc):
        # The portal's numbered pagination has 100 results per request.
        # Verify the range actually returned before admitting the page.
        def read_number(number: int) -> SearchPage:
            target = next_path._replace(path=f"/busca/pg/{number}").geturl()
            result = _page(target, fetch)
            if result.first != (number - 1) * 100 + 1 or result.last != min(number * 100, total):
                raise IncompleteInventoryError(f"Incorrect Prefeitura result range at {target}")
            return result

        with ThreadPoolExecutor(max_workers=4) as pool:
            for result in pool.map(read_number, range(2, (total + 99) // 100 + 1)):
                collect(result)
    else:
        seen_pages = {url}
        while page.next_link:
            url = urljoin(url, page.next_link)
            if urlsplit(url).netloc != urlsplit(base).netloc or url in seen_pages:
                raise IncompleteInventoryError(f"Invalid Prefeitura pagination link {url}")
            seen_pages.add(url)
            page = _page(url, fetch)
            collect(page)
    row_count = len(rows)
    if row_count != total:
        raise IncompleteInventoryError(f"Prefeitura reports {total} acts but listed {row_count} at {url}")
    yield from rows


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
