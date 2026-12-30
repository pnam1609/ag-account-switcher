#!/usr/bin/env node
/**
 * Deterministic, zero-dependency WOFF 1.0 product icon font generator for
 * AG Account Switcher (`extension/media/ag-icons.woff`).
 *
 * Converts the exact AG-4 Twin-Antigravity logo geometry from `extension/media/icon.svg`
 * into an OTS-compliant TrueType/WOFF1 glyph at U+EA01 (`$(ag-switcher-logo)`).
 *
 * Usage: node scripts/build-icon-font.mjs
 */

import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';
import * as zlib from 'node:zlib';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..');

const OUT_WOFF = path.join(repoRoot, 'extension', 'media', 'ag-icons.woff');

// Font metrics aligned with VS Code Codicons (1024 UPM square box)
const UNITS_PER_EM = 1024;
const ASCENDER = 896;
const DESCENDER = -128;
const ADVANCE_WIDTH = 1024;
const VIEWBOX_SIZE = 24;
const SCALE = UNITS_PER_EM / VIEWBOX_SIZE;
const ICON_CODEPOINT = 0xea01;

// ---------------------------------------------------------------------------
// 1. Exact AG-4 Twin Geometry (mirrors extension/media/icon.svg 1:1)
// ---------------------------------------------------------------------------

function evalCubic(p0, p1, p2, p3, t) {
  const mt = 1 - t;
  const mt2 = mt * mt;
  const t2 = t * t;
  return [
    mt2 * mt * p0[0] + 3 * mt2 * t * p1[0] + 3 * mt * t2 * p2[0] + t2 * t * p3[0],
    mt2 * mt * p0[1] + 3 * mt2 * t * p1[1] + 3 * mt * t2 * p2[1] + t2 * t * p3[1],
  ];
}

function evalCubicTangent(p0, p1, p2, p3, t) {
  const mt = 1 - t;
  const dx =
    3 * mt * mt * (p1[0] - p0[0]) +
    6 * mt * t * (p2[0] - p1[0]) +
    3 * t * t * (p3[0] - p2[0]);
  const dy =
    3 * mt * mt * (p1[1] - p0[1]) +
    6 * mt * t * (p2[1] - p1[1]) +
    3 * t * t * (p3[1] - p2[1]);
  const len = Math.hypot(dx, dy) || 1;
  return [dx / len, dy / len];
}

function sampleCubicChain(start, segments, stepsPerSegment = 24, closed = false) {
  const pts = [];
  let cur = start;
  for (let s = 0; s < segments.length; s++) {
    const [c1, c2, end] = segments[s];
    const startStep = s === 0 ? 0 : 1;
    const endStep = closed && s === segments.length - 1 ? stepsPerSegment - 1 : stepsPerSegment;
    for (let i = startStep; i <= endStep; i++) {
      pts.push(evalCubic(cur, c1, c2, end, i / stepsPerSegment));
    }
    cur = end;
  }
  return pts;
}

function sampleCircle(cx, cy, r, steps = 32) {
  const pts = [];
  for (let i = 0; i < steps; i++) {
    const angle = (i / steps) * Math.PI * 2;
    pts.push([cx + Math.cos(angle) * r, cy + Math.sin(angle) * r]);
  }
  return pts;
}

function segIntersect(a1, a2, b1, b2) {
  const dax = a2[0] - a1[0];
  const day = a2[1] - a1[1];
  const dbx = b2[0] - b1[0];
  const dby = b2[1] - b1[1];
  const denom = dax * dby - day * dbx;
  if (Math.abs(denom) < 1e-9) return null;
  const t = ((b1[0] - a1[0]) * dby - (b1[1] - a1[1]) * dbx) / denom;
  const u = ((b1[0] - a1[0]) * day - (b1[1] - a1[1]) * dax) / denom;
  if (t > 1e-5 && t < 1 - 1e-5 && u > 1e-5 && u < 1 - 1e-5) {
    return [a1[0] + t * dax, a1[1] + t * day];
  }
  return null;
}

/**
 * Removes any small self-intersecting bowtie loop on an offset polyline
 * (occurs on the inner side of a stroke when curvature radius < halfWidth).
 */
function trimOffsetSelfIntersections(poly) {
  const pts = poly.map((p) => [p[0], p[1]]);
  let changed = true;
  let guard = 0;
  while (changed && guard++ < 64) {
    changed = false;
    outer: for (let i = 0; i < pts.length - 3; i++) {
      const maxJ = Math.min(pts.length - 2, i + 28);
      for (let j = i + 2; j <= maxJ; j++) {
        const hit = segIntersect(pts[i], pts[i + 1], pts[j], pts[j + 1]);
        if (hit) {
          pts.splice(i + 1, j - i, hit);
          changed = true;
          break outer;
        }
      }
    }
  }
  return pts;
}

/**
 * Expands a stroked cubic Bezier chain with round caps into a single closed filled polygon.
 */
function expandStrokedCubicChain(start, segments, strokeWidth, stepsPerSegment = 28) {
  const half = strokeWidth / 2;
  const samples = [];
  let cur = start;
  for (let s = 0; s < segments.length; s++) {
    const [c1, c2, end] = segments[s];
    const startStep = s === 0 ? 0 : 1;
    for (let i = startStep; i <= stepsPerSegment; i++) {
      const t = i / stepsPerSegment;
      const pos = evalCubic(cur, c1, c2, end, t);
      const tan = evalCubicTangent(cur, c1, c2, end, t);
      samples.push({ pos, tan });
    }
    cur = end;
  }

  const leftRaw = samples.map(({ pos, tan }) => [pos[0] - tan[1] * half, pos[1] + tan[0] * half]);
  const rightRaw = samples.map(({ pos, tan }) => [pos[0] + tan[1] * half, pos[1] - tan[0] * half]);

  const left = trimOffsetSelfIntersections(leftRaw);
  const right = trimOffsetSelfIntersections(rightRaw);

  // Round cap at end
  const last = samples[samples.length - 1];
  const endNormalAngle = Math.atan2(last.tan[0], -last.tan[1]); // angle of left normal (-ty, tx)
  const endCap = [];
  const capSteps = 12;
  for (let i = 1; i < capSteps; i++) {
    // Sweep from +leftNormal through +tangent to +rightNormal (clockwise in Y-down SVG)
    const a = endNormalAngle - (i / capSteps) * Math.PI;
    endCap.push([last.pos[0] + Math.cos(a) * half, last.pos[1] + Math.sin(a) * half]);
  }

  // Round cap at start
  const first = samples[0];
  const startRightAngle = Math.atan2(-first.tan[0], first.tan[1]); // angle of right normal (ty, -tx)
  const startCap = [];
  for (let i = 1; i < capSteps; i++) {
    const a = startRightAngle - (i / capSteps) * Math.PI;
    startCap.push([first.pos[0] + Math.cos(a) * half, first.pos[1] + Math.sin(a) * half]);
  }

  return [...left, ...endCap, ...right.reverse(), ...startCap];
}

function toFontSpace(svgPts) {
  const mapped = [];
  for (const [sx, sy] of svgPts) {
    const fx = Math.round(sx * SCALE);
    const fy = Math.round(ASCENDER - sy * SCALE);
    const prev = mapped[mapped.length - 1];
    if (!prev || prev[0] !== fx || prev[1] !== fy) {
      mapped.push([fx, fy]);
    }
  }
  if (mapped.length > 1) {
    const first = mapped[0];
    const last = mapped[mapped.length - 1];
    if (first[0] === last[0] && first[1] === last[1]) {
      mapped.pop();
    }
  }
  return mapped;
}

/**
 * In TrueType Y-up coordinates, outer solid contours must be CLOCKWISE (negative signed area).
 */
function ensureClockwiseFontContour(pts) {
  let area2 = 0;
  for (let i = 0; i < pts.length; i++) {
    const [x1, y1] = pts[i];
    const [x2, y2] = pts[(i + 1) % pts.length];
    area2 += x1 * y2 - x2 * y1;
  }
  return area2 > 0 ? pts.slice().reverse() : pts;
}

function buildLogoContours() {
  // 1. Main Antigravity arch (solid fill)
  const mainArchSvg = sampleCubicChain(
    [9.5, 6.2],
    [
      [[13.83, 6.2], [13.09, 15.49], [16.57, 18.86]],
      [[17.78, 20.08], [16.46, 20.44], [15.62, 19.81]],
      [[12.35, 17.6], [12.56, 13.69], [9.5, 13.69]],
      [[6.44, 13.69], [6.65, 17.6], [3.38, 19.81]],
      [[2.54, 20.44], [1.22, 20.08], [2.43, 18.86]],
      [[5.91, 15.49], [5.17, 6.2], [9.5, 6.2]],
    ],
    22,
    true,
  );

  // 2. Account core orb (<circle cx="9.5" cy="18" r="1.85" />)
  const orbSvg = sampleCircle(9.5, 18, 1.85, 28);

  // 3. Offset standby twin contour (stroke-width="1.65", round cap/join)
  const twinArcSvg = expandStrokedCubicChain(
    [12.1, 3.7],
    [
      [[12.8, 2.9], [13.6, 2.6], [14.5, 2.6]],
      [[18.83, 2.6], [18.09, 11.89], [21.57, 15.26]],
      [[22.3, 15.98], [21.35, 16.45], [19.9, 15.8]],
    ],
    1.65,
    24,
  );

  return [
    ensureClockwiseFontContour(toFontSpace(mainArchSvg)),
    ensureClockwiseFontContour(toFontSpace(orbSvg)),
    ensureClockwiseFontContour(toFontSpace(twinArcSvg)),
  ];
}

// ---------------------------------------------------------------------------
// 2. Binary OpenType / TrueType Table Builders
// ---------------------------------------------------------------------------

function pad4(buf) {
  const rem = buf.length % 4;
  return rem === 0 ? buf : Buffer.concat([buf, Buffer.alloc(4 - rem)]);
}

function calcTableChecksum(buf) {
  const padded = pad4(buf);
  let sum = 0;
  for (let i = 0; i < padded.length; i += 4) {
    sum = (sum + padded.readUInt32BE(i)) >>> 0;
  }
  return sum >>> 0;
}

function encodeSimpleGlyph(contours) {
  let xMin = Infinity;
  let yMin = Infinity;
  let xMax = -Infinity;
  let yMax = -Infinity;

  const endPtsOfContours = [];
  const allPts = [];

  for (const contour of contours) {
    for (const [x, y] of contour) {
      if (x < xMin) xMin = x;
      if (y < yMin) yMin = y;
      if (x > xMax) xMax = x;
      if (y > yMax) yMax = y;
      allPts.push([x, y]);
    }
    endPtsOfContours.push(allPts.length - 1);
  }

  const flags = [];
  const xBytes = [];
  const yBytes = [];

  let prevX = 0;
  let prevY = 0;

  for (const [x, y] of allPts) {
    const dx = x - prevX;
    const dy = y - prevY;
    prevX = x;
    prevY = y;

    let flag = 0x01; // ON_CURVE_POINT

    if (dx === 0) {
      flag |= 0x10; // X_IS_SAME
    } else if (dx >= -255 && dx <= 255) {
      flag |= 0x02; // X_SHORT_VECTOR
      if (dx > 0) flag |= 0x10; // positive
      xBytes.push(Math.abs(dx));
    } else {
      xBytes.push((dx >> 8) & 0xff, dx & 0xff);
    }

    if (dy === 0) {
      flag |= 0x20; // Y_IS_SAME
    } else if (dy >= -255 && dy <= 255) {
      flag |= 0x04; // Y_SHORT_VECTOR
      if (dy > 0) flag |= 0x20; // positive
      yBytes.push(Math.abs(dy));
    } else {
      yBytes.push((dy >> 8) & 0xff, dy & 0xff);
    }

    flags.push(flag);
  }

  const headerSize = 10 + endPtsOfContours.length * 2 + 2;
  const header = Buffer.alloc(headerSize);
  header.writeInt16BE(contours.length, 0);
  header.writeInt16BE(xMin, 2);
  header.writeInt16BE(yMin, 4);
  header.writeInt16BE(xMax, 6);
  header.writeInt16BE(yMax, 8);
  let off = 10;
  for (const ep of endPtsOfContours) {
    header.writeUInt16BE(ep, off);
    off += 2;
  }
  header.writeUInt16BE(0, off); // instructionLength = 0

  const raw = Buffer.concat([header, Buffer.from(flags), Buffer.from(xBytes), Buffer.from(yBytes)]);
  return {
    buf: pad4(raw),
    bbox: { xMin, yMin, xMax, yMax },
    numPoints: allPts.length,
    numContours: contours.length,
  };
}

function buildCmapTable(codepoint, glyphId) {
  // Format 4 subtable mapping a single BMP codepoint + sentinel 0xFFFF
  const segCount = 2;
  const segCountX2 = segCount * 2;
  const searchRange = 4; // 2 * 2^floor(log2(2))
  const entrySelector = 1;
  const rangeShift = segCountX2 - searchRange;

  const subtable = Buffer.alloc(14 + segCount * 8 + 2);
  let o = 0;
  subtable.writeUInt16BE(4, o); o += 2; // format
  subtable.writeUInt16BE(subtable.length, o); o += 2; // length
  subtable.writeUInt16BE(0, o); o += 2; // language
  subtable.writeUInt16BE(segCountX2, o); o += 2;
  subtable.writeUInt16BE(searchRange, o); o += 2;
  subtable.writeUInt16BE(entrySelector, o); o += 2;
  subtable.writeUInt16BE(rangeShift, o); o += 2;

  // endCode
  subtable.writeUInt16BE(codepoint, o); o += 2;
  subtable.writeUInt16BE(0xffff, o); o += 2;
  // reservedPad
  subtable.writeUInt16BE(0, o); o += 2;
  // startCode
  subtable.writeUInt16BE(codepoint, o); o += 2;
  subtable.writeUInt16BE(0xffff, o); o += 2;
  // idDelta (mod 65536)
  const delta = (glyphId - codepoint) & 0xffff;
  subtable.writeUInt16BE(delta, o); o += 2;
  subtable.writeUInt16BE(1, o); o += 2; // 0xFFFF + 1 = 0 (.notdef)
  // idRangeOffset
  subtable.writeUInt16BE(0, o); o += 2;
  subtable.writeUInt16BE(0, o); o += 2;

  // cmap header with 2 records pointing to the same format 4 subtable:
  // (0, 3) Unicode BMP and (3, 1) Windows Unicode BMP
  const header = Buffer.alloc(4 + 2 * 8);
  header.writeUInt16BE(0, 0); // version
  header.writeUInt16BE(2, 2); // numTables
  const subOffset = header.length;
  // Record 0: platform 0, encoding 3
  header.writeUInt16BE(0, 4);
  header.writeUInt16BE(3, 6);
  header.writeUInt32BE(subOffset, 8);
  // Record 1: platform 3, encoding 1
  header.writeUInt16BE(3, 12);
  header.writeUInt16BE(1, 14);
  header.writeUInt32BE(subOffset, 16);

  return Buffer.concat([header, subtable]);
}

function buildNameTable() {
  const entries = [
    [0, 'AG Account Switcher'],
    [1, 'ag-switcher-icons'],
    [2, 'Regular'],
    [3, 'ag-switcher-icons-1.0'],
    [4, 'ag-switcher-icons'],
    [5, 'Version 1.0'],
    [6, 'ag-switcher-icons'],
  ];

  // Encode UTF-16BE for Platform 3, Encoding 1, Language 0x0409 (en-US)
  const stringBuffers = entries.map(([, str]) => {
    const b = Buffer.alloc(str.length * 2);
    for (let i = 0; i < str.length; i++) {
      b.writeUInt16BE(str.charCodeAt(i), i * 2);
    }
    return b;
  });

  const recordCount = entries.length;
  const headerLen = 6 + recordCount * 12;
  const header = Buffer.alloc(headerLen);
  header.writeUInt16BE(0, 0); // format 0
  header.writeUInt16BE(recordCount, 2);
  header.writeUInt16BE(headerLen, 4); // stringOffset

  let strOffset = 0;
  for (let i = 0; i < recordCount; i++) {
    const recOff = 6 + i * 12;
    const len = stringBuffers[i].length;
    header.writeUInt16BE(3, recOff); // platformID = Windows
    header.writeUInt16BE(1, recOff + 2); // encodingID = Unicode BMP
    header.writeUInt16BE(0x0409, recOff + 4); // languageID = en-US
    header.writeUInt16BE(entries[i][0], recOff + 6); // nameID
    header.writeUInt16BE(len, recOff + 8);
    header.writeUInt16BE(strOffset, recOff + 10);
    strOffset += len;
  }

  return Buffer.concat([header, ...stringBuffers]);
}

function buildHeadTable(bbox) {
  const b = Buffer.alloc(54);
  b.writeUInt32BE(0x00010000, 0); // majorVersion=1, minorVersion=0
  b.writeUInt32BE(0x00010000, 4); // fontRevision 1.0
  b.writeUInt32BE(0, 8); // checkSumAdjustment (patched after full SFNT assembly)
  b.writeUInt32BE(0x5f0f3cf5, 12); // magicNumber
  b.writeUInt16BE(0x000b, 16); // flags: baseline y=0, lsb x=0, integer ppem
  b.writeUInt16BE(UNITS_PER_EM, 18);
  // Deterministic timestamps (2026-01-01 00:00:00 UTC in Mac epoch seconds)
  const macEpoch2026 = 3850070400n;
  b.writeBigInt64BE(macEpoch2026, 20); // created
  b.writeBigInt64BE(macEpoch2026, 28); // modified
  b.writeInt16BE(bbox.xMin, 36);
  b.writeInt16BE(bbox.yMin, 38);
  b.writeInt16BE(bbox.xMax, 40);
  b.writeInt16BE(bbox.yMax, 42);
  b.writeUInt16BE(0, 44); // macStyle
  b.writeUInt16BE(8, 46); // lowestRecPPEM
  b.writeInt16BE(2, 48); // fontDirectionHint
  b.writeInt16BE(1, 50); // indexToLocFormat = 1 (long 32-bit offsets)
  b.writeInt16BE(0, 52); // glyphDataFormat
  return b;
}

function buildHheaTable(bbox) {
  const b = Buffer.alloc(36);
  b.writeUInt32BE(0x00010000, 0); // version 1.0
  b.writeInt16BE(ASCENDER, 4);
  b.writeInt16BE(DESCENDER, 6);
  b.writeInt16BE(0, 8); // lineGap
  b.writeUInt16BE(ADVANCE_WIDTH, 10); // advanceWidthMax
  b.writeInt16BE(bbox.xMin, 12); // minLeftSideBearing
  b.writeInt16BE(ADVANCE_WIDTH - bbox.xMax, 14); // minRightSideBearing
  b.writeInt16BE(bbox.xMax, 16); // xMaxExtent
  b.writeInt16BE(1, 18); // caretSlopeRise
  b.writeInt16BE(0, 20); // caretSlopeRun
  b.writeInt16BE(0, 22); // caretOffset
  // reserved 4x int16 = 0
  b.writeInt16BE(0, 32); // metricDataFormat
  b.writeUInt16BE(2, 34); // numberOfHMetrics (2 glyphs: .notdef + icon)
  return b;
}

function buildMaxpTable(numPoints, numContours) {
  const b = Buffer.alloc(32);
  b.writeUInt32BE(0x00010000, 0); // version 1.0
  b.writeUInt16BE(2, 4); // numGlyphs
  b.writeUInt16BE(numPoints, 6); // maxPoints
  b.writeUInt16BE(numContours, 8); // maxContours
  b.writeUInt16BE(0, 10); // maxCompositePoints
  b.writeUInt16BE(0, 12); // maxCompositeContours
  b.writeUInt16BE(1, 14); // maxZones
  b.writeUInt16BE(0, 16); // maxTwilightPoints
  b.writeUInt16BE(0, 18); // maxStorage
  b.writeUInt16BE(0, 20); // maxFunctionDefs
  b.writeUInt16BE(0, 22); // maxInstructionDefs
  b.writeUInt16BE(0, 24); // maxStackElements
  b.writeUInt16BE(0, 26); // maxSizeOfInstructions
  b.writeUInt16BE(0, 28); // maxComponentElements
  b.writeUInt16BE(0, 30); // maxComponentDepth
  return b;
}

function buildOs2Table() {
  const b = Buffer.alloc(96);
  b.writeUInt16BE(4, 0); // version 4
  b.writeInt16BE(ADVANCE_WIDTH, 2); // xAvgCharWidth
  b.writeUInt16BE(400, 4); // usWeightClass (Normal)
  b.writeUInt16BE(5, 6); // usWidthClass (Medium)
  b.writeUInt16BE(0, 8); // fsType (Installable embedding)
  b.writeInt16BE(650, 10); // ySubscriptXSize
  b.writeInt16BE(600, 12); // ySubscriptYSize
  b.writeInt16BE(0, 14); // ySubscriptXOffset
  b.writeInt16BE(75, 16); // ySubscriptYOffset
  b.writeInt16BE(650, 18); // ySuperscriptXSize
  b.writeInt16BE(600, 20); // ySuperscriptYSize
  b.writeInt16BE(0, 22); // ySuperscriptXOffset
  b.writeInt16BE(350, 24); // ySuperscriptYOffset
  b.writeInt16BE(50, 26); // yStrikeoutSize
  b.writeInt16BE(300, 28); // yStrikeoutPosition
  b.writeInt16BE(0, 30); // sFamilyClass
  // panose (10 bytes at 32..41) = 0
  // ulUnicodeRange1..4 (16 bytes at 42..57): bit 60 (Private Use Area) -> bit 28 of ulUnicodeRange2
  b.writeUInt32BE(0, 42);
  b.writeUInt32BE(1 << 28, 46);
  b.writeUInt32BE(0, 50);
  b.writeUInt32BE(0, 54);
  b.write('AGSW', 58, 4, 'ascii'); // achVendID
  b.writeUInt16BE(0x0040, 62); // fsSelection = REGULAR
  b.writeUInt16BE(ICON_CODEPOINT, 64); // usFirstCharIndex
  b.writeUInt16BE(ICON_CODEPOINT, 66); // usLastCharIndex
  b.writeInt16BE(ASCENDER, 68); // sTypoAscender
  b.writeInt16BE(DESCENDER, 70); // sTypoDescender
  b.writeInt16BE(0, 72); // sTypoLineGap
  b.writeUInt16BE(ASCENDER, 74); // usWinAscent
  b.writeUInt16BE(Math.abs(DESCENDER), 76); // usWinDescent
  b.writeUInt32BE(1, 78); // ulCodePageRange1 (Latin 1)
  b.writeUInt32BE(0, 82); // ulCodePageRange2
  b.writeInt16BE(512, 86); // sxHeight
  b.writeInt16BE(716, 88); // sCapHeight
  b.writeUInt16BE(0, 90); // usDefaultChar
  b.writeUInt16BE(0x0020, 92); // usBreakChar
  b.writeUInt16BE(1, 94); // usMaxContext
  return b;
}

function buildPostTable() {
  const b = Buffer.alloc(32);
  b.writeUInt32BE(0x00030000, 0); // format 3.0 (no PostScript glyph names)
  b.writeInt32BE(0, 4); // italicAngle
  b.writeInt16BE(-100, 8); // underlinePosition
  b.writeInt16BE(50, 10); // underlineThickness
  b.writeUInt32BE(0, 12); // isFixedPitch
  return b;
}

function buildHmtxTable(iconLsb) {
  const b = Buffer.alloc(8);
  // Glyph 0 (.notdef)
  b.writeUInt16BE(512, 0);
  b.writeInt16BE(0, 2);
  // Glyph 1 (ag-switcher-logo)
  b.writeUInt16BE(ADVANCE_WIDTH, 4);
  b.writeInt16BE(iconLsb, 6);
  return b;
}

function buildLocaTable(glyph0Len, glyph1Len) {
  const b = Buffer.alloc(12);
  b.writeUInt32BE(0, 0);
  b.writeUInt32BE(glyph0Len, 4);
  b.writeUInt32BE(glyph0Len + glyph1Len, 8);
  return b;
}

function buildTtfAndWoff(contours) {
  // Glyph 0 (.notdef): empty glyph (0 bytes)
  const glyph0Buf = Buffer.alloc(0);
  const iconGlyph = encodeSimpleGlyph(contours);
  const glyfBuf = Buffer.concat([glyph0Buf, iconGlyph.buf]);

  const tables = new Map([
    ['OS/2', buildOs2Table()],
    ['cmap', buildCmapTable(ICON_CODEPOINT, 1)],
    ['glyf', glyfBuf],
    ['head', buildHeadTable(iconGlyph.bbox)],
    ['hhea', buildHheaTable(iconGlyph.bbox)],
    ['hmtx', buildHmtxTable(iconGlyph.bbox.xMin)],
    ['loca', buildLocaTable(glyph0Buf.length, iconGlyph.buf.length)],
    ['maxp', buildMaxpTable(iconGlyph.numPoints, iconGlyph.numContours)],
    ['name', buildNameTable()],
    ['post', buildPostTable()],
  ]);

  // Sort table tags strictly by ASCII byte order (required by OpenType/WOFF spec)
  const sortedTags = Array.from(tables.keys()).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  const numTables = sortedTags.length;

  // Assemble SFNT first to compute head.checkSumAdjustment accurately
  let maxPow2 = 1;
  let entrySelector = 0;
  while (maxPow2 * 2 <= numTables) {
    maxPow2 *= 2;
    entrySelector++;
  }
  const searchRange = maxPow2 * 16;
  const rangeShift = numTables * 16 - searchRange;

  const sfntHeader = Buffer.alloc(12);
  sfntHeader.writeUInt32BE(0x00010000, 0); // sfntVersion (TrueType)
  sfntHeader.writeUInt16BE(numTables, 4);
  sfntHeader.writeUInt16BE(searchRange, 6);
  sfntHeader.writeUInt16BE(entrySelector, 8);
  sfntHeader.writeUInt16BE(rangeShift, 10);

  const dirBuf = Buffer.alloc(numTables * 16);
  let sfntOffset = 12 + numTables * 16;
  const sfntDataChunks = [];

  for (let i = 0; i < numTables; i++) {
    const tag = sortedTags[i];
    const data = tables.get(tag);
    const padded = pad4(data);
    const cs = calcTableChecksum(data);
    const off = i * 16;
    dirBuf.write(tag, off, 4, 'ascii');
    dirBuf.writeUInt32BE(cs, off + 4);
    dirBuf.writeUInt32BE(sfntOffset, off + 8);
    dirBuf.writeUInt32BE(data.length, off + 12);
    sfntDataChunks.push(padded);
    sfntOffset += padded.length;
  }

  const fullSfnt = Buffer.concat([sfntHeader, dirBuf, ...sfntDataChunks]);
  const wholeChecksum = calcTableChecksum(fullSfnt);
  const checkSumAdjustment = (0xb1b0afba - wholeChecksum) >>> 0;

  // Patch head.checkSumAdjustment in the head table buffer
  const headBuf = Buffer.from(tables.get('head'));
  headBuf.writeUInt32BE(checkSumAdjustment, 8);
  tables.set('head', headBuf);

  // Wrap tables into WOFF 1.0 container
  const woffHeaderSize = 44;
  const woffDirSize = numTables * 20;
  let woffOffset = woffHeaderSize + woffDirSize;

  const woffDir = Buffer.alloc(woffDirSize);
  const woffDataChunks = [];

  for (let i = 0; i < numTables; i++) {
    const tag = sortedTags[i];
    const raw = tables.get(tag);
    const deflated = zlib.deflateSync(raw, { level: 9 });
    const payload = deflated.length < raw.length ? deflated : raw;
    const paddedPayload = pad4(payload);
    const cs = calcTableChecksum(raw);

    const off = i * 20;
    woffDir.write(tag, off, 4, 'ascii');
    woffDir.writeUInt32BE(woffOffset, off + 4); // offset
    woffDir.writeUInt32BE(payload.length, off + 8); // compLength
    woffDir.writeUInt32BE(raw.length, off + 12); // origLength
    woffDir.writeUInt32BE(cs, off + 16); // origChecksum

    woffDataChunks.push(paddedPayload);
    woffOffset += paddedPayload.length;
  }

  const woffHeader = Buffer.alloc(woffHeaderSize);
  woffHeader.write('wOFF', 0, 4, 'ascii'); // signature
  woffHeader.writeUInt32BE(0x00010000, 4); // flavor (TrueType)
  woffHeader.writeUInt32BE(woffOffset, 8); // total WOFF length
  woffHeader.writeUInt16BE(numTables, 12);
  woffHeader.writeUInt16BE(0, 14); // reserved
  woffHeader.writeUInt32BE(fullSfnt.length, 16); // totalSfntSize
  woffHeader.writeUInt16BE(1, 20); // majorVersion
  woffHeader.writeUInt16BE(0, 22); // minorVersion
  // metaOffset, metaLength, metaOrigLength, privOffset, privLength = 0

  const woffBuf = Buffer.concat([woffHeader, woffDir, ...woffDataChunks]);
  return { woffBuf, bbox: iconGlyph.bbox, numPoints: iconGlyph.numPoints };
}

const contours = buildLogoContours();
const { woffBuf, bbox, numPoints } = buildTtfAndWoff(contours);
fs.mkdirSync(path.dirname(OUT_WOFF), { recursive: true });
fs.writeFileSync(OUT_WOFF, woffBuf);

console.log(
  `Built ${path.relative(repoRoot, OUT_WOFF)} (${woffBuf.length} bytes, ${contours.length} contours, ${numPoints} points, bbox=[${bbox.xMin},${bbox.yMin}..${bbox.xMax},${bbox.yMax}], codepoint=U+${ICON_CODEPOINT.toString(16).toUpperCase()})`,
);
