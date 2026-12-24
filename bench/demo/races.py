"""Demo races for the pictures in the manual, as a camera would write them.

    python3 bench/demo/races.py <new folder> [folder with the test photos]

Makes three races of freely licensed photos: names, times and series like those of a camera.
The photos are looked for by name, in `test-data/raw` unless another folder is given.
Also writes docs/img/CREDITS.md with the maker and licence of each.
"""

import csv
import random
import struct
import sys
from datetime import datetime, timedelta
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
PHOTOS = """
wm_15865445 wm_22999941 ov_5ea4fb0a-a1d1-4bb3-ac31-a182ec913872 wm_15870227
ov_e6b9aaf2-9a2b-4855-955c-3879bba36275 wm_15847801 wm_15863339 wm_193558127 wm_10579311
ov_b9144a31-d9ba-449f-86ad-f2e5015f47b9 wm_15856374 wm_1265560 wm_8367840 wm_16057187
ov_9a4cca84-2c78-4270-859b-1c72f51491dc ov_bc59778a-c78a-4a90-9a38-0b4ee528fbb0
ov_1774c7dc-1ad4-4416-98ec-c6d1d17e3af6 wm_15865495 wm_141423204 wm_60085757
ov_b979c0a9-b170-4399-850b-47bf91cb1014 wm_72447223 wm_31872444
ov_89ab5535-dc3e-4f2e-8bf2-1f70af9b4fcc ov_8f9fa4f2-5065-447c-90de-17c22a3c51ec
ov_3ce46024-2156-4302-9fb8-2d53b6c8100b wm_168444664
""".split()
RACES = [
    ("Motorcross Halle 20 september", datetime(2026, 9, 20, 9, 32, 41), 12, 412),
    ("Motorcross Lierop 6 september", datetime(2026, 9, 6, 10, 2, 3), 5, 3107),
    ("Motorcross Axel 23 augustus", datetime(2026, 8, 23, 9, 48, 30), 7, 1260),
]


def orientation(jpeg):
    """The Exif orientation of a photo, 1 when it has none."""
    i = jpeg.find(b"Exif\0\0", 0, 200)
    if i < 0:
        return 1
    tiff = jpeg[i + 6:]
    e = "<" if tiff[:2] == b"II" else ">"
    at = struct.unpack(e + "I", tiff[4:8])[0]
    for k in range(struct.unpack(e + "H", tiff[at:at + 2])[0]):
        entry = tiff[at + 2 + 12 * k:at + 14 + 12 * k]
        if struct.unpack(e + "H", entry[:2])[0] == 0x112:
            return struct.unpack(e + "H", entry[8:10])[0]
    return 1


def with_time(jpeg, when):
    """The same photo, taken at another moment."""
    rest, i = b"", 2
    while jpeg[i] == 0xFF and jpeg[i + 1] != 0xDA:  # keep every part but the old Exif
        n = struct.unpack(">H", jpeg[i + 2:i + 4])[0]
        if not (jpeg[i + 1] == 0xE1 and jpeg[i + 4:i + 8] == b"Exif"):
            rest += jpeg[i:i + 2 + n]
        i += 2 + n
    text = when.strftime("%Y:%m:%d %H:%M:%S").encode() + b"\0"
    hundredths = b"%02d\0\0" % (when.microsecond // 10000)
    ifd0 = struct.pack("<HHHIHHHHIII", 2, 0x112, 3, 1, orientation(jpeg), 0, 0x8769, 4, 1, 38, 0)
    exif = struct.pack("<HHHIIHHI", 2, 0x9003, 2, 20, 68, 0x9291, 2, 3) + hundredths + bytes(4)
    app1 = b"Exif\0\0II*\0" + struct.pack("<I", 8) + ifd0 + exif + text
    return jpeg[:2] + b"\xff\xe1" + struct.pack(">H", len(app1) + 2) + app1 + rest + jpeg[i:]


def main():
    target = Path(sys.argv[1]).resolve()
    source = Path(sys.argv[2]) if len(sys.argv) > 2 else REPO / "test-data/raw"
    there = {p.stem: p for p in source.rglob("*.jpg")}
    missing = [n for n in PHOTOS if n not in there]
    if missing:
        sys.exit(f"not found in {source}: {' '.join(missing)}\ntest-data/download.py fetches them")
    photos = [there[n].read_bytes() for n in PHOTOS]

    for name, now, rounds, number in RACES:
        folder = target / "Afbeeldingen/Foto's/2026" / name
        folder.mkdir(parents=True)
        rng = random.Random(name)
        first = number
        for r in range(rounds):  # a round of the track passes every rider once
            for photo in photos if r == 0 else rng.sample(photos, len(photos)):
                now += timedelta(seconds=rng.choice([7, 12, 19, 34, 48, 95]))
                for _ in range(rng.choice([2, 3, 4, 5, 6])):
                    now += timedelta(milliseconds=160)
                    number += 1
                    (folder / f"_DSC{number:04d}.JPG").write_bytes(with_time(photo, now))
            now += timedelta(minutes=rng.randint(14, 32))
        print(f"{name}: {number - first} photos until {now:%H:%M}")

    with open(REPO / "test-data/manifest.csv", newline="") as f:
        rows = {Path(r["file"]).stem: r for r in csv.DictReader(f)}
    lines = [f"| {r['author'].strip()} | {r['license']} | <{r['source_url']}> |" for r in sorted((rows[n] for n in PHOTOS), key=lambda r: r["author"].lower())]
    (REPO / "docs/img/CREDITS.md").write_text(
        "# Photos in the pictures of the manual\n\n"
        "The races in the pictures are made up. The photos in them are by these makers, who let\n"
        "everybody use them; only the date and time were changed. Made by `bench/demo/races.py`.\n\n"
        "| Maker | Licence | Source |\n|---|---|---|\n" + "\n".join(lines) + "\n")


main()
