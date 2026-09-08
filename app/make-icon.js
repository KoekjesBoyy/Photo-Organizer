#!/usr/bin/env node
// Dependency-free 1024x1024 PNG placeholder icon: orange rounded square with a
// white "MX" (letters drawn as thick anti-aliased line segments).
// Usage: node make-icon.js [out.png]
const fs = require("fs");
const zlib = require("zlib");
const path = require("path");

const SIZE = 1024;
const OUT = process.argv[2] || path.join(__dirname, "icon-src.png");

// ---- geometry helpers ------------------------------------------------------
function roundedRectSdf(px, py, cx, cy, hw, hh, r) {
  const dx = Math.abs(px - cx) - (hw - r);
  const dy = Math.abs(py - cy) - (hh - r);
  const ox = Math.max(dx, 0), oy = Math.max(dy, 0);
  return Math.sqrt(ox * ox + oy * oy) + Math.min(Math.max(dx, dy), 0) - r;
}
function segDist(px, py, ax, ay, bx, by) {
  const abx = bx - ax, aby = by - ay;
  const apx = px - ax, apy = py - ay;
  const t = Math.max(0, Math.min(1, (apx * abx + apy * aby) / (abx * abx + aby * aby)));
  const qx = ax + t * abx, qy = ay + t * aby;
  return Math.hypot(px - qx, py - qy);
}
// "MX" strokes in a 0..1 box (x,y), scaled below.
const STROKES = [
  // M (y = 1 is the top of the glyph box)
  [0.00, 0.00, 0.00, 1.00],
  [0.00, 1.00, 0.36, 0.34],
  [0.36, 0.34, 0.72, 1.00],
  [0.72, 1.00, 0.72, 0.00],
  // X
  [0.98, 0.00, 1.72, 1.00],
  [0.98, 1.00, 1.72, 0.00],
];
const LETTER_W = 1.72, LETTER_H = 1.0;
const scale = SIZE * 0.34; // letter height in px
const totalW = LETTER_W * scale;
const ox = (SIZE - totalW) / 2;
const oy = (SIZE - LETTER_H * scale) / 2;
const strokeHalf = SIZE * 0.045;

// ---- rasterize -------------------------------------------------------------
const bg = [0xea, 0x58, 0x0c]; // orange
const fg = [0xff, 0xff, 0xff];
const raw = Buffer.alloc((SIZE * 4 + 1) * SIZE);
const pad = SIZE * 0.06, radius = SIZE * 0.22;
for (let y = 0; y < SIZE; y++) {
  raw[y * (SIZE * 4 + 1)] = 0; // filter type: none
  for (let x = 0; x < SIZE; x++) {
    const px = x + 0.5, py = y + 0.5;
    // rounded square coverage (alpha)
    const d = roundedRectSdf(px, py, SIZE / 2, SIZE / 2, SIZE / 2 - pad, SIZE / 2 - pad, radius);
    const a = Math.max(0, Math.min(1, 0.5 - d));
    // letter coverage
    let ld = Infinity;
    for (const [x1, y1, x2, y2] of STROKES) {
      ld = Math.min(ld, segDist(px, py,
        ox + x1 * scale, oy + (1 - y1) * scale,
        ox + x2 * scale, oy + (1 - y2) * scale));
    }
    const l = Math.max(0, Math.min(1, strokeHalf - ld + 0.5));
    const r = Math.round(bg[0] + (fg[0] - bg[0]) * l);
    const g = Math.round(bg[1] + (fg[1] - bg[1]) * l);
    const b = Math.round(bg[2] + (fg[2] - bg[2]) * l);
    const o = y * (SIZE * 4 + 1) + 1 + x * 4;
    raw[o] = r; raw[o + 1] = g; raw[o + 2] = b; raw[o + 3] = Math.round(a * 255);
  }
}

// ---- PNG encode ------------------------------------------------------------
const crcTable = new Int32Array(256);
for (let n = 0; n < 256; n++) {
  let c = n;
  for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  crcTable[n] = c;
}
function crc32(buf) {
  let c = -1;
  for (let i = 0; i < buf.length; i++) c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ -1) >>> 0;
}
function chunk(type, data) {
  const len = Buffer.alloc(4); len.writeUInt32BE(data.length);
  const td = Buffer.concat([Buffer.from(type, "ascii"), data]);
  const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(td));
  return Buffer.concat([len, td, crc]);
}
const ihdr = Buffer.alloc(13);
ihdr.writeUInt32BE(SIZE, 0); ihdr.writeUInt32BE(SIZE, 4);
ihdr[8] = 8; ihdr[9] = 6; ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0; // 8-bit RGBA
const png = Buffer.concat([
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
  chunk("IHDR", ihdr),
  chunk("IDAT", zlib.deflateSync(raw, { level: 9 })),
  chunk("IEND", Buffer.alloc(0)),
]);
fs.writeFileSync(OUT, png);
console.log(`wrote ${OUT} (${SIZE}x${SIZE}, ${png.length} bytes)`);
