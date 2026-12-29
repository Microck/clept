"""Check exported routes, internal HTML links, sharing images and fragment targets."""

from html.parser import HTMLParser
import json
from pathlib import Path
from statistics import median
from urllib.parse import unquote, urljoin, urlsplit

SITE = Path(__file__).resolve().parents[1]
OUT = SITE / "out"
HOST = "clept.micr.dev"


class Document(HTMLParser):
    def __init__(self, path):
        super().__init__()
        self.links = set()
        self.anchors = set()
        self.feed(path.read_text(encoding="utf-8"))
        self.close()

    def handle_starttag(self, tag, attributes):
        values = dict(attributes)
        if tag == "meta" and values.get("property") == "og:image":
            self.links.add(values["content"])
        for key, value in attributes:
            if value and key in ("href", "src"):
                self.links.add(value)
            elif value and (key == "id" or (tag == "a" and key == "name")):
                self.anchors.add(value)


def check_benchmarks(path):
    """The downloadable numbers have to follow from their own trials, with every loss left in."""
    data = json.loads(path.read_text(encoding="utf-8"))
    rows = []
    for setup in data["setups"]:
        for one in setup["results"]:
            trials = one["trials"]
            first, *later = trials["open_ms"]
            expected = {
                "open_first_ms": first,
                "open_ms": median(later),
                "search_ms": median(trials["search_ms"]),
                "idle_mib": median(trials["idle_mib"]),
                "used_mib": median(trials["used_mib"]),
                "download_bytes": one["package"]["bytes"],
            }
            if len(later) != 20 or any(one["metrics"][key] != value for key, value in expected.items()):
                raise SystemExit(f"{setup['id']}, {one['tool']}: the numbers do not follow from the trials")
        clept, *rivals = setup["results"]
        if bool(rivals) != setup["compared"] or len(setup["comparison"]) != (len(data["metrics"]) if rivals else 0):
            raise SystemExit(f"{setup['id']}: incomplete comparison")
        for row in setup["comparison"]:
            best = min(one["metrics"][row["metric"]] for one in rivals)
            if (row["best_rival"], row["clept_is_lower"]) != (best, clept["metrics"][row["metric"]] < best):
                raise SystemExit(f"{setup['id']}, {row['metric']}: wrong comparison")
            rows.append(row["clept_is_lower"])
    if (data["summary"]["comparisons"], data["summary"]["clept_is_lower"]) != (len(rows), sum(rows)):
        raise SystemExit("the benchmark summary does not match its rows")


def main():
    expected = {
        "index.html",
        "speed/index.html",
        "benchmarks/index.html",
        "benchmarks/benchmark-results.json",
        "privacy/index.html",
        "install/index.html",
        "faq/index.html",
        "404.html",
        "api/search",
        "llms.txt",
        "llms-full.txt",
        "CNAME",
    }
    content = SITE / "content"
    for path in (content / "docs").rglob("*.mdx"):
        route = path.relative_to(content).with_suffix("")
        if route.name == "index":
            route = route.parent
        expected.add(str(route / "index.html"))
    missing = sorted(
        path for path in expected
        if not (OUT / path).is_file() or not (OUT / path).stat().st_size
    )
    if missing:
        raise SystemExit("missing or empty exports:\n" + "\n".join(missing))
    if (OUT / "CNAME").read_text().strip() != HOST:
        raise SystemExit("unexpected CNAME")
    if not json.loads((OUT / "api/search").read_text(encoding="utf-8")):
        raise SystemExit("empty search index")
    check_benchmarks(OUT / "benchmarks/benchmark-results.json")

    docs = {path: Document(path) for path in OUT.rglob("*.html")}
    broken = []
    links = 0
    for path, doc in docs.items():
        relative = path.relative_to(OUT).as_posix()
        url = f"https://{HOST}/{relative.removesuffix('index.html')}"
        for href in sorted(doc.links):
            target = urlsplit(urljoin(url, href))
            if target.scheme not in ("http", "https") or target.netloc != HOST:
                continue
            links += 1
            dest = OUT / unquote(target.path).lstrip("/")
            if dest.is_dir():
                dest /= "index.html"
            fragment = unquote(target.fragment)
            if not dest.is_file() or (fragment and dest in docs and fragment not in docs[dest].anchors):
                broken.append(f"{relative}: {href}")

    if broken:
        raise SystemExit("broken internal links:\n" + "\n".join(broken))
    print(f"verified {len(expected)} required exports and {links} internal links across {len(docs)} HTML pages")


if __name__ == "__main__":
    main()
