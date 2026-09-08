#!/usr/bin/env python3
"""
collect.py - the tool that originally built the MX Sorter test set.

It searches Wikimedia Commons (API) and Openverse (API) for openly licensed
motocross / supercross / enduro race photos, prioritises photos of riders on
the bike (where a number plate may be visible), downloads them into raw/ and
writes manifest.csv (+ hints.csv with weak labels).

You normally do NOT need this: to re-create the set from manifest.csv use
download.py. collect.py is kept so the set can be rebuilt / extended.

Dependency-free (Python 3 standard library only).

Usage:
    python3 collect.py candidates [--out candidates.json] [--sources commons,openverse] [--merge old.json]
    python3 collect.py download   [--candidates candidates.json] [--target 360] [--openverse 50]
    python3 collect.py all

Notes learned the hard way (September 2026):
  * commons.wikimedia.org API: ~1 request/2 s, otherwise HTTP 429 with Retry-After 45 s.
  * upload.wikimedia.org: hotlinking originals or non-standard thumbnail widths is
    rejected with HTTP 429 (Retry-After 600 s); only the standard widths work.
  * api.openverse.org anonymous: page_size <= 20 (else HTTP 401), 20 req/min, 200/day.
"""
import argparse
import csv
import hashlib
import heapq
import html
import json
import os
import random
import re
import struct
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor, as_completed

UA = "MXSorterBench/0.1 (test-data collection; github.com/KoekjesBoyy)"
HERE = os.path.dirname(os.path.abspath(__file__))
RAW_DIR = os.path.join(HERE, "raw")
MANIFEST = os.path.join(HERE, "manifest.csv")
HINTS = os.path.join(HERE, "hints.csv")
COMMONS_API = "https://commons.wikimedia.org/w/api.php"
OPENVERSE_API = "https://api.openverse.org/v1/images/"

MIN_LONG_SIDE = 800
MAX_BYTES = 20 * 1024 * 1024
# upload.wikimedia.org rejects (HTTP 429, Retry-After 600) hotlinked requests for
# originals and for thumbnails that are not one of the standard widths listed on
# https://www.mediawiki.org/wiki/Common_thumbnail_sizes . We therefore download
# every Commons file at the largest standard width strictly below its original
# width, capped at STD_MAX_WIDTH (1920 is the standard size closest to 2400).
STD_WIDTHS = [20, 40, 60, 120, 250, 330, 500, 960, 1280, 1920, 3840]
STD_MAX_WIDTH = 1920
API_DELAY = 2.0          # seconds between Commons API calls (be polite; 429s carry a 45 s Retry-After)
OPENVERSE_DELAY = 3.5    # anonymous Openverse: 20 req/min burst, 200/day
MAX_WORKERS = 2          # concurrent downloads (Commons requests are additionally serialised by PACER)
DOWNLOAD_DELAY = 0.5     # pause after every non-Commons remote download, per worker
PER_AUTHOR_CAP = 60      # diversity: max photos per author
NEGATIVE_SHARE = 0.12    # max share of "negative" (no rider) photos

SEARCH_TERMS = [
    "motocross filetype:bitmap", "supercross", "motocross rider", "MXGP",
    "MX2 motocross", "motocross race", "enduro race motorcycle",
    "motocross jump", "motocross start gate", "Motorcross", "crossmotor",
    "motocross des nations", "AMA motocross",
]
SEARCH_PAGES = 3  # x 50 results

SEED_CATEGORIES = [
    "Category:Motocross race moments",
    "Category:Motocross riders",
    "Category:Motocross in Belgium",
    "Category:Motocross in the Netherlands",
    "Category:Motocross in Germany",
    "Category:Motocross in France",
    "Category:Motocross in the United States",
    "Category:Supercross",
    "Category:Motocross World Championship",
    "Category:Motocross competitions",
    "Category:Motocross",
    "Category:Enduro",
    "Category:Motocross by country",
    "Category:Motocross by year",
]
MAX_CATEGORIES = 120
MAX_CAT_DEPTH = 3
CAT_PAGES = 2  # x 50 members per category

SKIP_SUBCAT = re.compile(
    r"(tracks?\b|circuits?\b|stamps?|videos?|templates?|environmental|equipment|"
    r"freestyle|fmx|logos?|maps?\b|helmets?|trophies|posters?|museums?|toys?|"
    r"scale models?|motorcycles$|by decade|by manufacturer|clothing|gear\b|"
    r"bicycle|bmx|quads?\b|atv|snow|sidecar|monuments?|buildings?|black and white|"
    r"people of|portraits?|drawings?|paintings?|artworks?|graphics|icons?)",
    re.I,
)
BOOST_SUBCAT = re.compile(
    r"(belgium|netherlands|germany|france|united states|grand prix|mxgp|mx2|mx1|"
    r"championship|world|race|moments|supercross|riders|motocross in \d{4}|"
    r"motocross of nations|des nations|enduro)",
    re.I,
)

OPENVERSE_QUERIES = ["motocross", "supercross", "dirt bike race", "motocross rider"]
OPENVERSE_PAGES = 8       # x 20 (anonymous callers get HTTP 401 for page_size > 20)
OPENVERSE_PAGE_SIZE = 20
OPENVERSE_LICENSES = "by,by-sa,cc0,pdm"

NUMCAT = re.compile(r"Number (\d+) on motorcycles")
POS = re.compile(
    r"\b(riders?|racers?|jumps?|jumping|airborne|whoops?|berm|corner|races?|racing|"
    r"gp|mxgp|mx1|mx2|mxon|supercross|championship|grand prix|holeshot|start|"
    r"moto ?\d|in actie|in action|motocross des nations|enduro|heat|final|qualif\w*|"
    r"practice|training|competition|competitors?|ama|pro motocross|arenacross|"
    r"rennen|fahrer|coureur|course|crossmotor|wedstrijd)\b",
    re.I,
)
NEG = re.compile(
    r"\b(map|logo|diagram|emblem|coat of arms|flag|poster|screenshot|drawing|sketch|"
    r"painting|illustration|statue|monument|museum|display|exhibition|exhibit|toy|"
    r"model kit|scale model|stamp|ticket|trophy|trophies|medal|helmet|jersey|boots|"
    r"goggles|bicycle|bmx|mountain bike|mtb|freestyle|fmx|stunt|aerial view|"
    r"satellite|crowd|spectators|audience|podium|paddock|pit ?lane|pits|portrait|"
    r"interview|autograph|press conference|award|ceremony|building|signage|entrance|"
    r"parking|camping|environmental|erosion|graffiti|cartoon|magazine|book|badge|"
    r"patch|sticker|track layout|circuit map|empty track|bulldozer|tractor|quad|atv|"
    r"snowmobile|pocket bike|minibike|kart|trials|speedway|flat track|ice racing|"
    r"hill ?climb|dragster|motorcycle show|salon|dealership|for sale|garage|"
    r"workshop|engine|exhaust|suspension|cutaway|parked|standing|stand|lineup|"
    r"team photo|group photo|fans?|sign|banner|tent|truck|van|trailer|circuit)\b",
    re.I,
)


# ----------------------------------------------------------------------------
# HTTP helpers
# ----------------------------------------------------------------------------
class Pacer:
    """Adaptive request spacing for upload.wikimedia.org thumbnail renders.
    Measured September 2026: a per-IP token bucket (burst ~3) refills roughly
    one fresh thumbnail render every 10-12 s; a 429 (Retry-After 10) is repeated for as long
    as requests keep arriving, so after a 429 we stay completely quiet."""

    def __init__(self, base=11.0, lo=9.0, hi=15.0):
        self.spacing, self.lo, self.hi = base, lo, hi
        self.ok_streak, self.last = 0, 0.0
        self.lock = threading.Lock()

    def wait(self):
        with self.lock:  # held while sleeping: serialises Commons requests
            dt = self.last + self.spacing - time.time()
            if dt > 0:
                time.sleep(dt)
            self.last = time.time()

    def report(self, ok, retry_after=None):
        with self.lock:
            if ok:
                self.ok_streak += 1
                if self.ok_streak >= 4:
                    self.spacing = max(self.lo, self.spacing - 0.5)
                    self.ok_streak = 0
            else:
                self.ok_streak = 0
                self.spacing = min(self.hi, self.spacing + 1.0)
                self.last = time.time() + (retry_after or 10) + 5  # quiet period


PACER = Pacer()


def http_get(url, timeout=90, tries=4, max_bytes=None, retry_on=(429, 500, 502, 503, 504), pacer=None):
    """GET url with a descriptive User-Agent. Returns (bytes, headers).
    If max_bytes is set and the body is larger, returns (None, headers)."""
    last = None
    for attempt in range(tries):
        try:
            if pacer:
                pacer.wait()
            req = urllib.request.Request(url, headers={"User-Agent": UA})
            with urllib.request.urlopen(req, timeout=timeout) as r:
                headers = r.headers
                cl = headers.get("Content-Length")
                if max_bytes and cl and cl.isdigit() and int(cl) > max_bytes:
                    return None, headers
                chunks, total = [], 0
                while True:
                    chunk = r.read(256 * 1024)
                    if not chunk:
                        break
                    total += len(chunk)
                    if max_bytes and total > max_bytes:
                        return None, headers
                    chunks.append(chunk)
                if pacer:
                    pacer.report(True)
                return b"".join(chunks), headers
        except urllib.error.HTTPError as e:
            last = e
            if e.code in retry_on and attempt < tries - 1:
                ra = e.headers.get("Retry-After") if e.headers else None
                ra = int(ra) if ra and ra.isdigit() else None
                if pacer and e.code == 429:
                    pacer.report(False, ra)
                    log(f"  HTTP 429 for {url[:90]} - quiet {(ra or 10) + 5}s, spacing now {pacer.spacing:.1f}s")
                    continue  # pacer.wait() sleeps through the quiet period
                wait = max(8 * (attempt + 1), ra or 0)
                log(f"  HTTP {e.code} for {url[:90]} - waiting {wait}s")
                time.sleep(wait)
                continue
            raise
        except (urllib.error.URLError, TimeoutError, ConnectionError, OSError) as e:
            last = e
            if attempt < tries - 1:
                time.sleep(3 * (attempt + 1))
                continue
            raise
    raise last  # pragma: no cover


def log(msg):
    print(msg, flush=True)


def strip_tags(s):
    return re.sub(r"<[^>]+>", "", s or "")


# ----------------------------------------------------------------------------
# Image helpers (dependency-free)
# ----------------------------------------------------------------------------
def jpeg_size(data):
    """Return (width, height) of a JPEG byte string, or None."""
    if not data.startswith(b"\xff\xd8\xff"):
        return None
    i, n = 2, len(data)
    while i + 9 < n:
        if data[i] != 0xFF:
            i += 1
            continue
        marker = data[i + 1]
        if marker == 0xFF:
            i += 1
            continue
        if marker in (0x01, 0xD8) or 0xD0 <= marker <= 0xD7:
            i += 2
            continue
        if marker == 0xD9:
            break
        seglen = struct.unpack(">H", data[i + 2:i + 4])[0]
        if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7,
                      0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
            h, w = struct.unpack(">HH", data[i + 5:i + 9])
            return (w, h)
        i += 2 + seglen
    return None


def jpeg_complete(data):
    """True if the JPEG ends with an EOI marker (ignoring trailing padding)."""
    tail = data[-64:].rstrip(b"\x00")
    return tail.endswith(b"\xff\xd9")


# ----------------------------------------------------------------------------
# Scoring
# ----------------------------------------------------------------------------
def score_candidate(c):
    text = " ".join([c.get("title", ""), c.get("description", ""), c.get("tags", "")])
    cats = c.get("categories", "")
    nums = NUMCAT.findall(cats)
    npos = len(set(m.lower() for m in POS.findall(text + " " + cats)))
    nneg = len(set(m.lower() for m in NEG.findall(text)))
    score = 4 * (1 if nums else 0) + min(3, npos) - 3 * min(2, nneg)
    if re.search(r"tracks?\||tracks?$", cats, re.I) and not nums:
        score -= 2
    if re.search(r"\b(19[0-9]\d)\b", c.get("title", "")) and not nums:
        score -= 1  # vintage scans: keep some, but not first
    c["plate_numbers"] = " ".join(sorted(set(nums), key=int))
    c["score"] = score
    c["bucket"] = "rider" if score >= 2 else ("negative" if score <= -2 else "neutral")
    return c


# ----------------------------------------------------------------------------
# Wikimedia Commons
# ----------------------------------------------------------------------------
def commons_query(params):
    p = {"action": "query", "format": "json", "formatversion": "2"}
    p.update(params)
    data, _ = http_get(COMMONS_API + "?" + urllib.parse.urlencode(p))
    time.sleep(API_DELAY)
    d = json.loads(data.decode("utf-8"))
    if "error" in d:
        raise RuntimeError("Commons API error: %s" % d["error"])
    return d


def commons_std_thumb(orig_url, orig_w, orig_h):
    """Return (thumb_url, width, height) for the largest standard-size thumbnail
    strictly narrower than the original (capped at STD_MAX_WIDTH), or None."""
    orig_url = orig_url.split("?")[0]
    m = re.match(r"^(https://upload\.wikimedia\.org/wikipedia/commons)/(?:thumb/)?([0-9a-f]/[0-9a-f]{2}/[^/]+)", orig_url)
    if not m or not orig_w or not orig_h:
        return None
    base, path = m.group(1), m.group(2)
    name = path.rsplit("/", 1)[1]
    widths = [w for w in STD_WIDTHS if w < orig_w and w <= STD_MAX_WIDTH]
    if not widths:
        return None
    w = widths[-1]
    h = max(1, int(round(orig_h * w / float(orig_w))))
    return ("%s/thumb/%s/%dpx-%s" % (base, path, w, name), w, h)


IMAGEINFO_PARAMS = {
    "prop": "imageinfo",
    "iiprop": "url|size|mime|extmetadata",
    "iiextmetadatafilter": "Artist|Credit|LicenseShortName|License|ImageDescription|Categories|ObjectName",
}


def commons_page_to_candidate(pg, stats):
    if pg.get("ns") != 6 or not pg.get("imageinfo"):
        return None
    ii = pg["imageinfo"][0]
    mime = ii.get("mime", "")
    if mime == "image/png":
        stats["png_skipped"] += 1
        return None
    if mime != "image/jpeg":
        stats["other_mime_skipped"] += 1
        return None
    w, h = ii.get("width", 0) or 0, ii.get("height", 0) or 0
    if max(w, h) < MIN_LONG_SIDE:
        stats["too_small"] += 1
        return None
    em = ii.get("extmetadata", {}) or {}

    def emv(k):
        return html.unescape(strip_tags(str(em.get(k, {}).get("value", "")))).strip()

    orig_url = (ii.get("url") or "").split("?")[0]
    std = commons_std_thumb(orig_url, w, h)
    if not std:
        stats["no_std_thumb"] += 1
        return None
    url, tw, th = std
    if max(tw, th) < MIN_LONG_SIDE:
        stats["too_small"] += 1
        return None
    return {
        "id": "wm_%d" % pg["pageid"],
        "source": "wikimedia_commons",
        "title": pg.get("title", ""),
        "source_url": ii.get("descriptionurl", "https://commons.wikimedia.org/?curid=%d" % pg["pageid"]),
        "download_url": url,
        "author": re.sub(r"\s+", " ", emv("Artist") or emv("Credit")),
        "license": emv("LicenseShortName") or emv("License"),
        "orig_w": w, "orig_h": h, "orig_bytes": ii.get("size", 0),
        "orig_url": orig_url,
        "thumb_w": tw, "thumb_h": th,
        "description": emv("ImageDescription")[:500],
        "categories": emv("Categories"),
        "found_via": [],
    }


def collect_commons(stats):
    cands = {}

    def add(pg, via):
        c = commons_page_to_candidate(pg, stats)
        if c is None:
            return
        if c["id"] in cands:
            cands[c["id"]]["found_via"].append(via)
        else:
            c["found_via"].append(via)
            cands[c["id"]] = c

    # 1) full-text searches
    for term in SEARCH_TERMS:
        params = {"generator": "search", "gsrnamespace": "6", "gsrsearch": term, "gsrlimit": "50"}
        params.update(IMAGEINFO_PARAMS)
        cont = {}
        for page in range(SEARCH_PAGES):
            q = dict(params)
            q.update(cont)
            try:
                d = commons_query(q)
            except Exception as e:
                log(f"search {term!r} page {page}: {e}")
                break
            pages = d.get("query", {}).get("pages", [])
            for pg in pages:
                add(pg, "search:" + term)
            log(f"search {term!r} page {page + 1}: {len(pages)} results, {len(cands)} candidates total")
            cont = d.get("continue")
            if not cont:
                break

    # 2) categories (BFS with priority, bounded)
    visited = set()
    heap = []
    for i, cat in enumerate(SEED_CATEGORIES):
        heapq.heappush(heap, (-100 + i, 0, cat))
    n_cats = 0
    while heap and n_cats < MAX_CATEGORIES:
        prio, depth, cat = heapq.heappop(heap)
        if cat in visited:
            continue
        visited.add(cat)
        n_cats += 1
        params = {"generator": "categorymembers", "gcmtitle": cat, "gcmtype": "file|subcat",
                  "gcmlimit": "50"}
        params.update(IMAGEINFO_PARAMS)
        cont = {}
        n_files = 0
        for page in range(CAT_PAGES):
            q = dict(params)
            q.update(cont)
            try:
                d = commons_query(q)
            except Exception as e:
                log(f"category {cat!r} page {page}: {e}")
                break
            for pg in d.get("query", {}).get("pages", []):
                if pg.get("ns") == 14:
                    sub = pg["title"]
                    if sub in visited or depth + 1 > MAX_CAT_DEPTH:
                        continue
                    name = sub.replace("Category:", "")
                    if SKIP_SUBCAT.search(name):
                        continue
                    sp = -depth * 10
                    if BOOST_SUBCAT.search(name):
                        sp -= 5
                    m = re.search(r"\b(19\d\d|20\d\d)\b", name)
                    if m and int(m.group(1)) < 1995:
                        sp += 8
                    heapq.heappush(heap, (sp, depth + 1, sub))
                elif pg.get("ns") == 6:
                    n_files += 1
                    add(pg, "cat:" + cat)
            cont = d.get("continue")
            if not cont:
                break
        log(f"[{n_cats}/{MAX_CATEGORIES}] {cat} (depth {depth}): {n_files} files, "
            f"{len(cands)} candidates total, {len(heap)} cats queued")
    stats["commons_categories_visited"] = n_cats
    return list(cands.values())


# ----------------------------------------------------------------------------
# Openverse
# ----------------------------------------------------------------------------
def collect_openverse(stats):
    cands = {}
    stopped = False
    for q in OPENVERSE_QUERIES:
        if stopped:
            break
        for page in range(1, OPENVERSE_PAGES + 1):
            params = {"q": q, "page_size": str(OPENVERSE_PAGE_SIZE), "page": str(page), "license": OPENVERSE_LICENSES}
            url = OPENVERSE_API + "?" + urllib.parse.urlencode(params)
            try:
                data, _ = http_get(url, tries=1)
            except urllib.error.HTTPError as e:
                if e.code == 429:
                    log(f"openverse: 429 rate limited on {q!r} page {page} - stopping Openverse")
                    stopped = True
                    stats["openverse_rate_limited"] = True
                    break
                log(f"openverse {q!r} page {page}: HTTP {e.code} - next query")
                break
            except Exception as e:
                log(f"openverse {q!r} page {page}: {e}")
                break
            d = json.loads(data.decode("utf-8"))
            results = d.get("results", [])
            for r in results:
                if r.get("mature"):
                    continue
                if (r.get("provider") or "") == "wikimedia":
                    stats["openverse_wikimedia_skipped"] += 1
                    continue  # already covered by the Commons API
                u = r.get("url") or ""
                if not u.lower().split("?")[0].endswith((".jpg", ".jpeg")):
                    stats["openverse_non_jpeg_skipped"] += 1
                    continue
                w, h = r.get("width") or 0, r.get("height") or 0
                if w and h and max(w, h) < MIN_LONG_SIDE:
                    stats["too_small"] += 1
                    continue
                lic = (r.get("license") or "").upper()
                ver = r.get("license_version") or ""
                lic_str = ("CC " + lic + (" " + ver if ver else "")).strip() if lic not in ("PDM",) else "Public Domain Mark"
                if lic == "CC0":
                    lic_str = "CC0 " + ver if ver else "CC0"
                cid = "ov_" + r["id"]
                if cid in cands:
                    continue
                cands[cid] = {
                    "id": cid,
                    "source": "openverse",
                    "title": r.get("title") or "",
                    "source_url": r.get("foreign_landing_url") or "",
                    "download_url": u,
                    "author": r.get("creator") or "",
                    "license": lic_str,
                    "orig_w": w, "orig_h": h, "orig_bytes": r.get("filesize") or 0,
                    "thumb_w": w, "thumb_h": h,
                    "description": "",
                    "categories": "",
                    "tags": " ".join(t.get("name", "") for t in (r.get("tags") or [])),
                    "found_via": ["openverse:" + q],
                }
            log(f"openverse {q!r} page {page}/{d.get('page_count')}: {len(results)} results, "
                f"{len(cands)} candidates total")
            if page >= (d.get("page_count") or 0):
                break
            time.sleep(OPENVERSE_DELAY)
    return list(cands.values())


# ----------------------------------------------------------------------------
# Download / select
# ----------------------------------------------------------------------------
def download_one(c):
    """Fetch a candidate (or reuse an identical-named file already in raw/ from an
    earlier, interrupted run) and validate it. Returns (status, candidate, extra)."""
    local = os.path.join(RAW_DIR, c["id"] + ".jpg")
    headers = {}
    if os.path.exists(local):
        with open(local, "rb") as f:
            data = f.read()
        c["_reused"] = True
    else:
        is_commons = "upload.wikimedia.org" in c["download_url"]
        try:
            data, headers = http_get(c["download_url"], max_bytes=MAX_BYTES, tries=6,
                                     pacer=PACER if is_commons else None)
        except Exception as e:
            return ("error", c, str(e))
        finally:
            if not is_commons:
                time.sleep(DOWNLOAD_DELAY)
    if data is None:
        return ("too_big", c, "")
    if not data.startswith(b"\xff\xd8\xff"):
        return ("not_jpeg", c, "")
    dims = jpeg_size(data)
    if not dims:
        return ("corrupt", c, "")
    cl = headers.get("Content-Length")
    if cl and cl.isdigit() and int(cl) != len(data):
        return ("truncated", c, "")
    if not jpeg_complete(data):
        return ("truncated", c, "")
    if max(dims) < MIN_LONG_SIDE:
        return ("small", c, "")
    sha = hashlib.sha256(data).hexdigest()
    return ("ok", c, (data, dims, sha))


def ordered(cands, rnd):
    riders = [c for c in cands if c["bucket"] == "rider"]
    neutral = [c for c in cands if c["bucket"] == "neutral"]
    negative = [c for c in cands if c["bucket"] == "negative"]
    rnd.shuffle(riders)
    rnd.shuffle(neutral)
    rnd.shuffle(negative)
    riders.sort(key=lambda c: -c["score"])
    return riders, neutral, negative


class Selector:
    def __init__(self, target, stats):
        self.target = target
        self.stats = stats
        self.accepted = []
        self.seen_sha = set()
        self.author_count = {}
        self.neg_count = 0
        self.max_neg = int(target * NEGATIVE_SHARE)
        os.makedirs(RAW_DIR, exist_ok=True)

    def want(self):
        return len(self.accepted) < self.target

    def consider(self, cands, want, pool):
        """Download candidates in order until `want` more are accepted."""
        start = len(self.accepted)
        it = iter(cands)
        while len(self.accepted) - start < want:
            batch = []
            while len(batch) < MAX_WORKERS * 3:
                try:
                    c = next(it)
                except StopIteration:
                    break
                if c["bucket"] == "negative" and self.neg_count >= self.max_neg:
                    self.stats["negative_cap_skipped"] += 1
                    continue
                if self.author_count.get(c["author"], 0) >= PER_AUTHOR_CAP:
                    self.stats["author_cap_skipped"] += 1
                    continue
                batch.append(c)
            if not batch:
                break
            results = list(pool.map(download_one, batch))
            for status, c, extra in results:
                if len(self.accepted) - start >= want:
                    break
                if status != "ok":
                    self.stats["dl_" + status] += 1
                    log(f"  skip {c['id']} ({status}) {c['title'][:60]} {extra[:80] if extra else ''}")
                    continue
                data, (w, h), sha = extra
                if sha in self.seen_sha:
                    self.stats["dl_duplicate"] += 1
                    log(f"  skip {c['id']} (duplicate sha256) {c['title'][:60]}")
                    continue
                if self.author_count.get(c["author"], 0) >= PER_AUTHOR_CAP:
                    self.stats["author_cap_skipped"] += 1
                    continue
                if c["bucket"] == "negative":
                    if self.neg_count >= self.max_neg:
                        self.stats["negative_cap_skipped"] += 1
                        continue
                    self.neg_count += 1
                self.seen_sha.add(sha)
                self.author_count[c["author"]] = self.author_count.get(c["author"], 0) + 1
                fname = c["id"] + ".jpg"
                with open(os.path.join(RAW_DIR, fname), "wb") as f:
                    f.write(data)
                rec = dict(c)
                rec.update({"file": fname, "width": w, "height": h, "sha256": sha, "bytes": len(data)})
                self.accepted.append(rec)
                log(f"  {'kept' if c.get('_reused') else 'ok  '} {fname} {w}x{h} [{c['bucket']} {c['score']:+d}] {c['title'][:60]}")
        return len(self.accepted) - start

    def remove_orphans(self):
        """Delete files in raw/ that are not part of the accepted set (e.g. rejected
        duplicates left behind by an interrupted run), so raw/ == manifest.csv."""
        keep = {r["file"] for r in self.accepted}
        removed = 0
        for name in os.listdir(RAW_DIR):
            if name.lower().endswith(".jpg") and name not in keep:
                os.remove(os.path.join(RAW_DIR, name))
                removed += 1
                log(f"  removed orphan {name}")
        return removed


def write_outputs(accepted):
    accepted = sorted(accepted, key=lambda r: r["file"])
    with open(MANIFEST, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["file", "source", "source_url", "download_url", "author", "license",
                    "width", "height", "sha256"])
        for r in accepted:
            w.writerow([r["file"], r["source"], r["source_url"], r["download_url"], r["author"],
                        r["license"], r["width"], r["height"], r["sha256"]])
    with open(HINTS, "w", newline="", encoding="utf-8") as f:
        w = csv.writer(f)
        w.writerow(["file", "title", "bucket", "score", "plate_numbers_from_categories", "found_via"])
        for r in accepted:
            w.writerow([r["file"], r["title"], r["bucket"], r["score"], r.get("plate_numbers", ""),
                        ";".join(sorted(set(r["found_via"])))[:300]])
    log(f"wrote {MANIFEST} ({len(accepted)} rows) and {HINTS}")


# ----------------------------------------------------------------------------
def cmd_candidates(args):
    from collections import Counter
    stats = Counter()
    sources = [x.strip() for x in args.sources.split(",") if x.strip()]
    merged = []
    if args.merge and os.path.exists(args.merge):
        with open(args.merge, encoding="utf-8") as f:
            blob = json.load(f)
        stats.update(blob.get("stats", {}))
        merged = [c for c in blob["candidates"] if
                  ("commons" not in sources and c["source"] == "wikimedia_commons") or
                  ("openverse" not in sources and c["source"] == "openverse")]
        log(f"merge: kept {len(merged)} existing candidates from {args.merge}")
    t0 = time.time()
    commons = collect_commons(stats) if "commons" in sources else []
    log(f"Commons: {len(commons)} candidates in {time.time() - t0:.0f}s")
    ov = collect_openverse(stats) if "openverse" in sources else []
    log(f"Openverse: {len(ov)} candidates")
    allc = [score_candidate(c) for c in merged + commons + ov]
    buckets = Counter((c["source"], c["bucket"]) for c in allc)
    log(f"buckets: {dict(buckets)}")
    with open(args.out, "w", encoding="utf-8") as f:
        json.dump({"stats": dict(stats), "candidates": allc}, f, ensure_ascii=False, indent=0)
    log(f"wrote {args.out}; stats={dict(stats)}")


def cmd_download(args):
    from collections import Counter
    with open(args.candidates, encoding="utf-8") as f:
        blob = json.load(f)
    cands = []
    stats = Counter(blob.get("stats", {}))
    for c in blob["candidates"]:
        if c["source"] == "wikimedia_commons":
            std = commons_std_thumb(c.get("orig_url") or c["download_url"], c.get("orig_w"), c.get("orig_h"))
            if not std:
                stats["no_std_thumb"] += 1
                continue
            c["download_url"], c["thumb_w"], c["thumb_h"] = std
            if max(c["thumb_w"], c["thumb_h"]) < MIN_LONG_SIDE:
                stats["too_small"] += 1
                continue
        cands.append(score_candidate(c))
    rnd = random.Random(args.seed)
    commons = [c for c in cands if c["source"] == "wikimedia_commons"]
    ov = [c for c in cands if c["source"] == "openverse"]
    wr, wn, wg = ordered(commons, rnd)
    orr, on, og = ordered(ov, rnd)
    sel = Selector(args.target, stats)
    ov_target = min(args.openverse, len(ov))
    with ThreadPoolExecutor(max_workers=MAX_WORKERS) as pool:
        # Openverse first (small, rate-limited API already done; downloads are from Flickr etc.)
        got_ov = sel.consider(orr + on + og, ov_target, pool)
        log(f"Openverse accepted: {got_ov}")
        # Commons fills the rest: riders first, then neutral, then (capped) negatives
        got = sel.consider(wr + wn + wg, args.target - len(sel.accepted), pool)
        log(f"Commons accepted: {got}")
    sel.remove_orphans()
    write_outputs(sel.accepted)
    b = Counter(r["bucket"] for r in sel.accepted)
    s = Counter(r["source"] for r in sel.accepted)
    log(f"DONE: {len(sel.accepted)} files; buckets={dict(b)}; sources={dict(s)}; stats={dict(stats)}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("candidates")
    a.add_argument("--out", default=os.path.join(HERE, "candidates.json"))
    a.add_argument("--sources", default="commons,openverse", help="comma list: commons,openverse")
    a.add_argument("--merge", default=None, help="existing candidates.json; its entries for sources "
                   "NOT being re-collected are kept")
    b = sub.add_parser("download")
    b.add_argument("--candidates", default=os.path.join(HERE, "candidates.json"))
    b.add_argument("--target", type=int, default=360)
    b.add_argument("--openverse", type=int, default=50, help="how many Openverse photos to include")
    b.add_argument("--seed", type=int, default=20260908)
    c = sub.add_parser("all")
    c.add_argument("--out", default=os.path.join(HERE, "candidates.json"))
    c.add_argument("--target", type=int, default=360)
    c.add_argument("--openverse", type=int, default=50)
    c.add_argument("--seed", type=int, default=20260908)
    c.add_argument("--sources", default="commons,openverse")
    c.add_argument("--merge", default=None)
    args = ap.parse_args()
    if args.cmd == "candidates":
        cmd_candidates(args)
    elif args.cmd == "download":
        cmd_download(args)
    else:
        cmd_candidates(args)
        args.candidates = args.out
        cmd_download(args)


if __name__ == "__main__":
    main()
