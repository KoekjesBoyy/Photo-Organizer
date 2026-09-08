#!/usr/bin/env python3
"""
download.py - re-create the MX Sorter test set (test-data/raw/) from manifest.csv.

Dependency-free: Python 3 standard library only (urllib). Works on macOS,
Linux and Windows.

    python3 test-data/download.py              # download what is missing
    python3 test-data/download.py --check      # only verify existing files
    python3 test-data/download.py --force      # re-download everything
    python3 test-data/download.py --jobs 2     # fewer parallel downloads

Every file in manifest.csv is fetched from its download_url (Wikimedia
Commons / Flickr etc.), checked to be a complete JPEG with the expected
dimensions, and compared against the recorded sha256.

Wikimedia Commons files are standard-size thumbnails (1920 px wide or the
largest standard width below the original). upload.wikimedia.org allows a
single client only about one fresh thumbnail render every 10-12 s and answers
faster requests with HTTP 429, so Commons downloads are paced (one at a time,
adaptive spacing, a quiet pause after every 429). A full re-download therefore
takes roughly an hour; other hosts (Flickr) are fetched in parallel. A sha256 mismatch is
reported as a WARNING but the file is kept if it is a valid JPEG of the same
size (Commons occasionally re-encodes thumbnails, which changes the bytes but
not the picture). Files that are corrupt or too small are deleted.

Please keep --jobs small (default 4, the maximum): these are free public services.
"""
import argparse
import csv
import hashlib
import os
import struct
import sys
import threading
import time
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor

UA = "MXSorterBench/0.1 (test-data collection; github.com/KoekjesBoyy)"
HERE = os.path.dirname(os.path.abspath(__file__))
MIN_LONG_SIDE = 800
MAX_BYTES = 20 * 1024 * 1024


def jpeg_size(data):
    """Return (width, height) of a JPEG byte string, or None if not a JPEG."""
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
    return data[-64:].rstrip(b"\x00").endswith(b"\xff\xd9")


class Pacer:
    """Adaptive spacing for upload.wikimedia.org thumbnail requests (per-IP
    token bucket, burst ~3, refilling one render per 10-12 s; a 429 carries Retry-After 10
    and repeats for as long as requests keep coming, so stay quiet after one)."""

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
                self.last = time.time() + (retry_after or 10) + 5


PACER = Pacer()


def fetch(url, tries=6):
    last = None
    pacer = PACER if "upload.wikimedia.org" in url else None
    for attempt in range(tries):
        try:
            if pacer:
                pacer.wait()
            req = urllib.request.Request(url, headers={"User-Agent": UA})
            with urllib.request.urlopen(req, timeout=120) as r:
                chunks, total = [], 0
                while True:
                    chunk = r.read(256 * 1024)
                    if not chunk:
                        break
                    total += len(chunk)
                    if total > MAX_BYTES:
                        raise ValueError("file larger than %d bytes" % MAX_BYTES)
                    chunks.append(chunk)
                if pacer:
                    pacer.report(True)
                return b"".join(chunks)
        except urllib.error.HTTPError as e:
            last = e
            if e.code in (429, 500, 502, 503, 504) and attempt < tries - 1:
                ra = e.headers.get("Retry-After") if e.headers else None
                ra = int(ra) if ra and ra.isdigit() else None
                if pacer and e.code == 429:
                    pacer.report(False, ra)  # pacer.wait() sleeps through the quiet period
                    continue
                if ra and ra > 120:
                    raise  # a long ban (600 s): do not stall the whole run
                time.sleep(max(8 * (attempt + 1), ra or 0))
                continue
            raise
        except (urllib.error.URLError, TimeoutError, ConnectionError, OSError) as e:
            last = e
            if attempt < tries - 1:
                time.sleep(3 * (attempt + 1))
                continue
            raise
    raise last


def check_bytes(row, data):
    """Return (ok, message). ok=False means the file must not be kept."""
    dims = jpeg_size(data)
    if not dims:
        return False, "not a JPEG / corrupt header"
    if not jpeg_complete(data):
        return False, "truncated JPEG (no EOI marker)"
    if max(dims) < MIN_LONG_SIDE:
        return False, "too small: %dx%d" % dims
    exp = (int(row["width"]), int(row["height"]))
    if dims != exp:
        return False, "dimensions %dx%d differ from manifest %dx%d" % (dims + exp)
    sha = hashlib.sha256(data).hexdigest()
    if sha != row["sha256"]:
        return True, "WARNING sha256 differs from manifest (image re-encoded upstream?)"
    return True, "ok"


def process(row, dest, force, check_only):
    path = os.path.join(dest, row["file"])
    if os.path.exists(path) and not force:
        with open(path, "rb") as f:
            data = f.read()
        ok, msg = check_bytes(row, data)
        if ok:
            return ("kept", row["file"], msg)
        if check_only:
            os.remove(path)
            return ("removed", row["file"], msg)
        os.remove(path)
    if check_only:
        return ("missing", row["file"], "not downloaded")
    try:
        data = fetch(row["download_url"])
    except Exception as e:
        return ("failed", row["file"], "%s: %s" % (row["download_url"], e))
    ok, msg = check_bytes(row, data)
    if not ok:
        return ("failed", row["file"], msg)
    with open(path, "wb") as f:
        f.write(data)
    return ("downloaded", row["file"], msg)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--manifest", default=os.path.join(HERE, "manifest.csv"))
    ap.add_argument("--dest", default=os.path.join(HERE, "raw"))
    ap.add_argument("--jobs", type=int, default=4, help="parallel downloads (max 4 please)")
    ap.add_argument("--force", action="store_true", help="re-download even if the file exists")
    ap.add_argument("--check", action="store_true", help="verify existing files only, download nothing")
    args = ap.parse_args()

    with open(args.manifest, newline="", encoding="utf-8") as f:
        rows = list(csv.DictReader(f))
    os.makedirs(args.dest, exist_ok=True)
    jobs = max(1, min(4, args.jobs))
    counts = {}
    problems = []
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        for status, name, msg in pool.map(lambda r: process(r, args.dest, args.force, args.check), rows):
            counts[status] = counts.get(status, 0) + 1
            if status in ("failed", "removed", "missing") or msg.startswith("WARNING"):
                problems.append("%s %s: %s" % (status, name, msg))
                print("%-10s %s  %s" % (status, name, msg), flush=True)
            elif status == "downloaded":
                print("%-10s %s" % (status, name), flush=True)
    print("\nmanifest rows: %d  %s" % (len(rows), "  ".join("%s=%d" % kv for kv in sorted(counts.items()))))
    if problems:
        print("%d problem(s):" % len(problems))
        for p in problems:
            print("  " + p)
    present = sum(1 for r in rows if os.path.exists(os.path.join(args.dest, r["file"])))
    print("files present in %s: %d/%d" % (args.dest, present, len(rows)))
    sys.exit(0 if present == len(rows) else 1)


if __name__ == "__main__":
    main()
