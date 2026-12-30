#!/usr/bin/env node
/**
 * Extracts a specific SemVer section (`## [<version>]`) from CHANGELOG.md
 * for GitHub Release descriptions.
 *
 * Usage:
 *   node scripts/extract-release-notes.mjs <version-or-tag> [--changelog <path>] [--out <path>] [--github-output <path>]
 *
 * Behavior:
 *   - Strips a leading `v` (e.g. `v1.0.0` -> `1.0.0`).
 *   - Matches only the exact Keep a Changelog heading `## [<version>]` (or `## <version>`),
 *     stopping before the next `## ` heading or bottom reference link block.
 *   - If `--out` is provided and the section is non-empty, writes the trimmed notes to `--out`.
 *   - If `--github-output` is provided, writes `notes_path=<out>` (or empty `notes_path=` when
 *     no matching section exists so callers can safely fall back to GitHub auto-generated notes).
 */

import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const repoRoot = path.resolve(__dirname, '..');

function escapeRegExp(str) {
  return str.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function normalizeVersion(raw) {
  return String(raw || '')
    .trim()
    .replace(/^refs\/tags\//, '')
    .replace(/^v/, '')
    .trim();
}

export function extractChangelogSection(markdown, rawVersion) {
  const version = normalizeVersion(rawVersion);
  if (!version) {
    return '';
  }

  const lines = String(markdown || '').split(/\r?\n/);
  const escaped = escapeRegExp(version);
  const startRe = new RegExp(`^##\\s+(?:\\[v?${escaped}\\]|v?${escaped})(?:\\s|$)`);
  const nextSectionRe = /^##\s+/;
  const linkRefRe = /^\[[^\]]+\]:\s+https?:\/\//i;

  let startIdx = -1;
  for (let i = 0; i < lines.length; i++) {
    if (startRe.test(lines[i].trim())) {
      startIdx = i + 1;
      break;
    }
  }

  if (startIdx === -1) {
    return '';
  }

  const collected = [];
  for (let i = startIdx; i < lines.length; i++) {
    const trimmed = lines[i].trim();
    if (nextSectionRe.test(trimmed) || linkRefRe.test(trimmed)) {
      break;
    }
    collected.push(lines[i]);
  }

  while (collected.length > 0 && collected[0].trim() === '') {
    collected.shift();
  }
  while (
    collected.length > 0 &&
    (collected[collected.length - 1].trim() === '' || /^-{3,}$/.test(collected[collected.length - 1].trim()))
  ) {
    collected.pop();
  }

  return collected.join('\n');
}

function parseArgs(argv) {
  let version = '';
  let changelogPath = path.join(repoRoot, 'CHANGELOG.md');
  let outPath = '';
  let githubOutputPath = '';

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === '--changelog' && argv[i + 1]) {
      changelogPath = path.resolve(argv[++i]);
    } else if (arg === '--out' && argv[i + 1]) {
      outPath = argv[++i];
    } else if (arg === '--github-output' && argv[i + 1]) {
      githubOutputPath = argv[++i];
    } else if (!arg.startsWith('--') && !version) {
      version = arg;
    } else {
      throw new Error(`Unrecognized argument: ${arg}`);
    }
  }

  return { version, changelogPath, outPath, githubOutputPath };
}

function main() {
  const { version, changelogPath, outPath, githubOutputPath } = parseArgs(process.argv.slice(2));
  const normalized = normalizeVersion(version);
  if (!normalized) {
    console.error('Usage: node scripts/extract-release-notes.mjs <version-or-tag> [--changelog <path>] [--out <path>] [--github-output <path>]');
    process.exit(1);
  }

  const markdown = fs.existsSync(changelogPath) ? fs.readFileSync(changelogPath, 'utf8') : '';
  const notes = extractChangelogSection(markdown, normalized);

  let emittedPath = '';
  if (notes.length > 0) {
    if (outPath) {
      const resolvedOut = path.resolve(outPath);
      fs.mkdirSync(path.dirname(resolvedOut), { recursive: true });
      fs.writeFileSync(resolvedOut, `${notes}\n`, 'utf8');
      emittedPath = outPath;
      console.log(`Extracted CHANGELOG.md section for v${normalized} (${notes.length} chars) -> ${outPath}`);
    } else {
      process.stdout.write(`${notes}\n`);
    }
  } else {
    if (outPath && fs.existsSync(path.resolve(outPath))) {
      fs.unlinkSync(path.resolve(outPath));
    }
    console.log(`No CHANGELOG.md section found for v${normalized}; falling back to GitHub generated release notes.`);
  }

  if (githubOutputPath) {
    fs.appendFileSync(githubOutputPath, `notes_path=${emittedPath}\n`, 'utf8');
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === __filename) {
  main();
}
