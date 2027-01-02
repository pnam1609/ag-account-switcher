#!/usr/bin/env node
/**
 * Zero-Dependency Pure-Docs & Governance Fast-Gate Verifier.
 *
 * Runs in < 100ms on a bare Node.js runtime (zero `npm ci` or Rust compile) to
 * validate pure documentation / Markdown / community-template PRs and pushes
 * when full 3-OS Rust + Headless Chromium + Electron Playwright E2E jobs are
 * skipped in CI (`preflight` Docs Fast-Gate) or diff-aware local pre-push.
 *
 * Enforces 100% of documentation & governance invariants checked by Suite A:
 *   1. Zero filesystem symlinks or tracked git symlinks (`120000`) / gitlinks (`160000`).
 *   2. Required governance & sponsor files exist with exact casing (`README.md`,
 *      `CONTRIBUTING.md`, `SECURITY.md`, `AGENTS.md`, `.github/PULL_REQUEST_TEMPLATE.md`,
 *      `.github/FUNDING.yml` with `pnam1609`).
 *   3. `.agents/` pure-Markdown supply-chain hygiene (`100%` `.md`, `1..8` skills,
 *      every `SKILL.md <= 150` lines with exact-case `SKILL.md` filename).
 *   4. Exact case-sensitive relative link resolution across all repo & `.agents/`
 *      Markdown documents (including extensionless & bare relative links outside
 *      code blocks/spans), plus `extension/README.md` VSIX root-containment check.
 *   5. Dual-Changelog (`CHANGELOG.md` === `extension/CHANGELOG.md` + `## [Unreleased]`),
 *      Dual-License (`LICENSE` === `extension/LICENSE` + MIT text), and storefront
 *      `extension/README.md` placeholder hygiene.
 */
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const defaultRepoRoot = path.resolve(__dirname, '..');

export const PURE_DOCS_PATH_PATTERN =
  '^(?:README\\.md|CONTRIBUTING\\.md|SECURITY\\.md|CHANGELOG\\.md|AGENTS\\.md|LICENSE|extension\\/(?:CHANGELOG\\.md|README\\.md|LICENSE)|\\.agents\\/(?:[^/]+\\/)*[^/]+\\.md|docs\\/(?:[^/]+\\/)*[^/]+\\.(?:md|png|jpg|jpeg|svg|webp|gif)|\\.github\\/(?:PULL_REQUEST_TEMPLATE\\.md|FUNDING\\.yml|CODEOWNERS|ISSUE_TEMPLATE\\/[^/]+\\.(?:yml|yaml|md)))$';

const PURE_DOCS_PATH_RE = new RegExp(PURE_DOCS_PATH_PATTERN);
const MD_INLINE_IMAGE_RE =
  /(?<!(?<!\\)(?:\\\\)*\\)!\[(?:\\.|[^\[\]\\]|\[(?:\\.|[^\[\]\\])*\])*\]\(\s*(?:<([^>#\r\n]+)(?:#[^>\r\n]*)?>|((?:\\.|[^()#\s\\]|\((?:\\.|[^()#\s\\])*\))+)(?:#(?:\\.|[^)\s\\]|\((?:\\.|[^)\s\\])*\))*)?)(?:\s+(?:"[^"]*"|'[^']*'|\([^)]*\)))?\s*\)/g;
const MD_INLINE_LINK_RE =
  /(?<!(?<!\\)(?:\\\\)*\\)\[(?:\\.|[^\[\]\\]|\[(?:\\.|[^\[\]\\])*\])*\]\(\s*(?:<([^>#\r\n]+)(?:#[^>\r\n]*)?>|((?:\\.|[^()#\s\\]|\((?:\\.|[^()#\s\\])*\))+)(?:#(?:\\.|[^)\s\\]|\((?:\\.|[^)\s\\])*\))*)?)(?:\s+(?:"[^"]*"|'[^']*'|\([^)]*\)))?\s*\)/g;
const MD_REF_DEF_RE =
  /^[ \t]{0,3}\[(?!\^)(?:\\.|[^\[\]\\]|\[(?:\\.|[^\[\]\\])*\])+\]:[ \t]*(?:\r?\n[ \t]*)?(?:<([^>#\r\n]+)(?:#[^>\r\n]*)?>|([^#\s]+)(?:#[^\s]*)?)(?:[ \t]+(?:"[^"]*"|'[^']*'|\([^)]*\)))?[ \t]*$/gm;
const HTML_LINK_OR_IMG_TAG_RE = /<(?:a|img)\b(?:"[^"]*"|'[^']*'|[^>"'])*>/gi;
const HTML_HREF_OR_SRC_ATTR_RE =
  /(?:^|\s)(?:href|src)\s*=\s*(?:"([^"#\r\n]*)(?:#[^"\r\n]*)?"|'([^'#\r\n]*)(?:#[^'\r\n]*)?'|([^\s>"'#]+)(?:#[^\s>"']*)?)/gi;
const HTML_COMMENT_OR_INLINE_CODE_RE =
  /<!--[\s\S]*?-->|(?<![`])(`+)(?!`)(?:(?!\r?\n[ \t]*\r?\n)[\s\S])*?(?<![`])\1(?!`)/g;
const URI_SCHEME_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

/**
 * Strip fenced code blocks (3+ backticks or tildes, honoring CommonMark §4.5
 * backtick-free backtick-fence info strings and fence length so 4-backtick
 * carousels properly enclose 3-backtick inner blocks) and then scan HTML
 * comments and paragraph-bounded CommonMark §6.1 inline code spans in a single
 * left-to-right pass so `` `<!--` `` inside inline code never pairs with a
 * later `-->` across paragraphs.
 */
export function stripMarkdownCodeBlocksAndSpans(markdown) {
  const keptLines = [];
  let activeFenceChar = '';
  let activeFenceLen = 0;

  for (const line of markdown.split(/\r?\n/)) {
    const fenceMatch = /^[ \t]*(`{3,}|~{3,})(.*)$/.exec(line);
    if (fenceMatch) {
      const marker = fenceMatch[1];
      const rest = fenceMatch[2];
      // CommonMark §4.5: info strings for backtick code fences cannot contain backticks
      // (prevents a prose line starting with ```inline``` from opening a fake unclosed fence).
      if (!activeFenceChar && (marker[0] !== '`' || !rest.includes('`'))) {
        activeFenceChar = marker[0];
        activeFenceLen = marker.length;
        continue;
      }
      if (activeFenceChar && marker[0] === activeFenceChar && marker.length >= activeFenceLen && rest.trim() === '') {
        activeFenceChar = '';
        activeFenceLen = 0;
        continue;
      }
    }
    if (!activeFenceChar) {
      keptLines.push(line);
    }
  }

  return keptLines
    .join('\r\n')
    .replace(HTML_COMMENT_OR_INLINE_CODE_RE, (match, backticks) =>
      backticks ? 'code' : /\r?\n[ \t]*\r?\n/.test(match) ? '\r\n\r\n' : '',
    );
}

/**
 * Extract all Markdown image, inline link (including nested clickable badge/image
 * links `[![Alt](img)](href)`, balanced brackets in labels, and balanced
 * parentheses in destinations), reference-definition, and raw HTML `<a href>` /
 * `<img src>` targets from stripped Markdown content.
 */
export function extractMarkdownLinkTargets(cleanMarkdown) {
  const targets = [];
  const normalizeTarget = (val) => String(val || '').trim().replace(/\\([()])/g, '$1');

  const withoutImages = cleanMarkdown.replace(MD_INLINE_IMAGE_RE, (_full, angleTarget, bareTarget) => {
    const target = normalizeTarget(angleTarget || bareTarget);
    if (target) targets.push(target);
    return 'img';
  });

  MD_INLINE_LINK_RE.lastIndex = 0;
  let linkMatch;
  while ((linkMatch = MD_INLINE_LINK_RE.exec(withoutImages)) !== null) {
    const target = normalizeTarget(linkMatch[1] || linkMatch[2]);
    if (target) targets.push(target);
  }

  MD_REF_DEF_RE.lastIndex = 0;
  let refMatch;
  while ((refMatch = MD_REF_DEF_RE.exec(withoutImages)) !== null) {
    const target = normalizeTarget(refMatch[1] || refMatch[2]);
    if (target) targets.push(target);
  }

  HTML_LINK_OR_IMG_TAG_RE.lastIndex = 0;
  let tagMatch;
  while ((tagMatch = HTML_LINK_OR_IMG_TAG_RE.exec(withoutImages)) !== null) {
    HTML_HREF_OR_SRC_ATTR_RE.lastIndex = 0;
    let attrMatch;
    while ((attrMatch = HTML_HREF_OR_SRC_ATTR_RE.exec(tagMatch[0])) !== null) {
      const target = String(attrMatch[1] || attrMatch[2] || attrMatch[3] || '').trim();
      if (target) targets.push(target);
    }
  }

  return targets;
}

/**
 * Return true strictly when `relPath` is a pure documentation, pure-Markdown
 * `.agents/` governance/skill file, static documentation image, or non-executable
 * GitHub community template/metadata file.
 */
export function isPureDocsOrGovernancePath(relPath) {
  if (typeof relPath !== 'string' || relPath.length === 0) {
    return false;
  }
  if (/[\r\n\0]/.test(relPath)) {
    return false;
  }
  const normalized = relPath.replace(/\\/g, '/');
  if (normalized.startsWith('/') || normalized.endsWith('/')) {
    return false;
  }
  const segments = normalized.split('/');
  if (segments.some((seg) => seg.length === 0 || seg === '.' || seg === '..')) {
    return false;
  }
  return PURE_DOCS_PATH_RE.test(normalized);
}

/**
 * Return true strictly when `paths` is a non-empty array and every entry passes
 * `isPureDocsOrGovernancePath`. Empty or malformed inputs fail closed (`false`).
 */
export function areAllPathsPureDocsOrGovernance(paths) {
  return Array.isArray(paths) && paths.length > 0 && paths.every((p) => isPureDocsOrGovernancePath(p));
}

/**
 * Evaluate raw JSON from GitHub REST API (`/pulls/{n}/files?per_page=100` array
 * or `/compare/{base}...{head}` object) and return `true` strictly when every
 * touched `filename` (and optional `previous_filename` on renames) is a pure
 * docs/governance path within pagination bounds. Fails closed (`false`) on any
 * parse error, empty diff, pagination overflow, diverged compare, or code file.
 */
export function isGitHubApiPayloadPureDocs(rawJson, mode) {
  if (typeof rawJson !== 'string' || rawJson.trim().length === 0) {
    return false;
  }
  let parsed;
  try {
    parsed = JSON.parse(rawJson);
  } catch {
    return false;
  }

  let items;
  if (mode === 'pr-files') {
    if (!Array.isArray(parsed) || parsed.length === 0 || parsed.length >= 100) {
      return false;
    }
    items = parsed;
  } else if (mode === 'compare') {
    if (
      !parsed ||
      typeof parsed !== 'object' ||
      (parsed.status !== 'ahead' && parsed.status !== 'identical') ||
      !Array.isArray(parsed.files) ||
      parsed.files.length === 0 ||
      parsed.files.length >= 250
    ) {
      return false;
    }
    items = parsed.files;
  } else {
    return false;
  }

  for (const item of items) {
    if (!item || typeof item !== 'object' || typeof item.filename !== 'string') {
      return false;
    }
    if (!isPureDocsOrGovernancePath(item.filename)) {
      return false;
    }
    if (item.previous_filename != null) {
      if (typeof item.previous_filename !== 'string' || !isPureDocsOrGovernancePath(item.previous_filename)) {
        return false;
      }
    }
  }
  return true;
}

function createExactCaseChecker(repoRoot) {
  const dirEntriesCache = new Map();
  return (absTarget) => {
    const rel = path.relative(repoRoot, absTarget);
    if (!rel || rel.startsWith('..') || path.isAbsolute(rel)) {
      return false;
    }
    const segments = rel.split(path.sep);
    let cur = repoRoot;
    for (const seg of segments) {
      let entries = dirEntriesCache.get(cur);
      if (!entries) {
        if (!fs.existsSync(cur)) return false;
        const st = fs.lstatSync(cur);
        if (st.isSymbolicLink() || !st.isDirectory()) return false;
        entries = new Set(fs.readdirSync(cur));
        dirEntriesCache.set(cur, entries);
      }
      if (!entries.has(seg)) return false;
      cur = path.join(cur, seg);
      const curStat = fs.lstatSync(cur);
      if (curStat.isSymbolicLink()) return false;
    }
    return true;
  };
}

function walkFilesCheckingSymlinks(rootDir, symlinkViolations, repoRoot, filterFn = () => true) {
  const results = [];
  if (!fs.existsSync(rootDir)) {
    return results;
  }
  const rootStat = fs.lstatSync(rootDir);
  if (rootStat.isSymbolicLink()) {
    symlinkViolations.push(path.relative(repoRoot, rootDir).replace(/\\/g, '/'));
    return results;
  }
  if (!rootStat.isDirectory()) {
    return results;
  }

  const stack = [rootDir];
  while (stack.length > 0) {
    const dir = stack.pop();
    for (const entry of fs.readdirSync(dir)) {
      const full = path.join(dir, entry);
      const st = fs.lstatSync(full);
      if (st.isSymbolicLink()) {
        symlinkViolations.push(path.relative(repoRoot, full).replace(/\\/g, '/'));
        continue;
      }
      if (st.isDirectory()) {
        stack.push(full);
      } else if (st.isFile() && filterFn(full)) {
        results.push(full);
      }
    }
  }
  return results.sort();
}

/**
 * Audit `repoRoot` for all documentation, `.agents/`, sponsor/governance files,
 * Dual-Changelog, Dual-License, relative Markdown link, and anti-symlink invariants.
 * Throws an `Error` with an actionable diagnostic message if any check fails.
 */
export function verifyDocsFastGate(repoRoot = defaultRepoRoot, options = {}) {
  const root = path.resolve(repoRoot);
  const extDir = path.join(root, 'extension');
  const existsExactCase = createExactCaseChecker(root);
  const symlinkViolations = [];

  // 1. Filesystem & Git index anti-symlink check (SUP-002)
  const topLevelDocCandidates = [
    path.join(root, 'README.md'),
    path.join(root, 'CONTRIBUTING.md'),
    path.join(root, 'SECURITY.md'),
    path.join(root, 'CHANGELOG.md'),
    path.join(root, 'AGENTS.md'),
    path.join(root, 'LICENSE'),
    path.join(extDir, 'CHANGELOG.md'),
    path.join(extDir, 'README.md'),
    path.join(extDir, 'LICENSE'),
    path.join(root, '.github', 'PULL_REQUEST_TEMPLATE.md'),
    path.join(root, '.github', 'FUNDING.yml'),
    path.join(root, '.github', 'CODEOWNERS'),
  ];
  for (const candidate of topLevelDocCandidates) {
    if (fs.existsSync(candidate) && fs.lstatSync(candidate).isSymbolicLink()) {
      symlinkViolations.push(path.relative(root, candidate).replace(/\\/g, '/'));
    }
  }

  const agentsDir = path.join(root, '.agents');
  if (!fs.existsSync(agentsDir) || fs.lstatSync(agentsDir).isSymbolicLink() || !fs.statSync(agentsDir).isDirectory()) {
    throw new Error('.agents directory must exist as a real directory (non-symlink)');
  }

  const allAgentFiles = walkFilesCheckingSymlinks(agentsDir, symlinkViolations, root);
  const docsMdFiles = walkFilesCheckingSymlinks(path.join(root, 'docs'), symlinkViolations, root, (f) =>
    f.endsWith('.md'),
  );
  const issueTemplateMdFiles = walkFilesCheckingSymlinks(
    path.join(root, '.github', 'ISSUE_TEMPLATE'),
    symlinkViolations,
    root,
    (f) => f.endsWith('.md'),
  );

  if (options.checkGitIndex !== false && fs.existsSync(path.join(root, '.git'))) {
    const lsOut = execFileSync('git', ['ls-files', '-s'], {
      cwd: root,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    for (const line of lsOut.split(/\r?\n/)) {
      const trimmed = line.trim();
      if (!trimmed) continue;
      if (trimmed.startsWith('120000 ') || trimmed.startsWith('160000 ')) {
        const tabIdx = trimmed.indexOf('\t');
        const trackedPath = tabIdx >= 0 ? trimmed.slice(tabIdx + 1) : trimmed;
        symlinkViolations.push(`git-index:${trackedPath}`);
      }
    }
  }

  if (symlinkViolations.length > 0) {
    throw new Error(`Forbidden symlinks or gitlinks detected (SUP-002): ${symlinkViolations.join(', ')}`);
  }

  // 2. Required repository governance & sponsor file presence (CQL-005)
  const requiredGovernanceFiles = [
    [path.join(root, 'README.md'), 'README.md'],
    [path.join(root, 'CONTRIBUTING.md'), 'CONTRIBUTING.md'],
    [path.join(root, 'SECURITY.md'), 'SECURITY.md'],
    [path.join(root, 'AGENTS.md'), 'AGENTS.md'],
    [path.join(root, '.github', 'PULL_REQUEST_TEMPLATE.md'), '.github/PULL_REQUEST_TEMPLATE.md'],
    [path.join(root, '.github', 'FUNDING.yml'), '.github/FUNDING.yml'],
  ];
  for (const [reqPath, label] of requiredGovernanceFiles) {
    if (!existsExactCase(reqPath)) {
      throw new Error(`${label} must exist with exact casing`);
    }
  }
  const fundingRaw = fs.readFileSync(path.join(root, '.github', 'FUNDING.yml'), 'utf8');
  if (!fundingRaw.includes('pnam1609')) {
    throw new Error('.github/FUNDING.yml must configure github sponsor pnam1609');
  }

  // 3. .agents/ pure-Markdown supply-chain & skill line-cap hygiene (SUP-006)
  const nonMdAgentFiles = allAgentFiles
    .filter((f) => !f.endsWith('.md'))
    .map((f) => path.relative(root, f).replace(/\\/g, '/'));
  if (nonMdAgentFiles.length > 0) {
    throw new Error(`Non-Markdown files forbidden under .agents/: ${nonMdAgentFiles.join(', ')}`);
  }

  const skillsDir = path.join(agentsDir, 'skills');
  if (!fs.existsSync(skillsDir) || !fs.statSync(skillsDir).isDirectory()) {
    throw new Error('.agents/skills directory must exist');
  }
  const skillDirs = fs
    .readdirSync(skillsDir, { withFileTypes: true })
    .filter((d) => d.isDirectory())
    .map((d) => d.name)
    .sort();
  if (skillDirs.length < 1 || skillDirs.length > 8) {
    throw new Error(`Expected 1..8 local skills under .agents/skills, found ${skillDirs.length}: ${skillDirs.join(', ')}`);
  }

  const skillSizeViolations = [];
  for (const skillName of skillDirs) {
    const skillMd = path.join(skillsDir, skillName, 'SKILL.md');
    if (!existsExactCase(skillMd)) {
      throw new Error(`Missing exact-case SKILL.md for skill '${skillName}'`);
    }
    const lineCount = fs.readFileSync(skillMd, 'utf8').split(/\r?\n/).length;
    if (lineCount > 150) {
      skillSizeViolations.push(`${skillName}/SKILL.md (${lineCount} lines > 150 cap)`);
    }
  }
  if (skillSizeViolations.length > 0) {
    throw new Error(`SKILL.md line cap violations: ${skillSizeViolations.join(', ')}`);
  }

  // 4. Dual-Changelog & Dual-License parity (CQL-005)
  const rootChangelogPath = path.join(root, 'CHANGELOG.md');
  const extChangelogPath = path.join(extDir, 'CHANGELOG.md');
  if (!existsExactCase(rootChangelogPath) || !existsExactCase(extChangelogPath)) {
    throw new Error('Both CHANGELOG.md and extension/CHANGELOG.md must exist with exact casing');
  }
  const rootChangelog = fs.readFileSync(rootChangelogPath, 'utf8').replace(/\r\n/g, '\n');
  const extChangelog = fs.readFileSync(extChangelogPath, 'utf8').replace(/\r\n/g, '\n');
  if (rootChangelog !== extChangelog) {
    throw new Error('CHANGELOG.md and extension/CHANGELOG.md must remain identical (update both files together)');
  }
  if (!/^## \[Unreleased\]\s*$/m.test(rootChangelog)) {
    throw new Error('CHANGELOG.md must contain a "## [Unreleased]" section for upcoming develop changes');
  }

  // 5. Exact case-sensitive relative Markdown link check across docs, .agents, changelogs, and root/extension docs
  const extReadmePath = path.join(extDir, 'README.md');
  if (!existsExactCase(extReadmePath)) {
    throw new Error('extension/README.md must exist with exact casing');
  }
  const extReadmeRaw = fs.readFileSync(extReadmePath, 'utf8');
  if (extReadmeRaw.includes('antigravity-community')) {
    throw new Error('extension/README.md must not reference placeholder antigravity-community URLs');
  }

  const markdownFilesToAudit = [
    ...allAgentFiles,
    ...docsMdFiles,
    ...issueTemplateMdFiles,
    path.join(root, 'README.md'),
    extReadmePath,
    rootChangelogPath,
    extChangelogPath,
    path.join(root, 'CONTRIBUTING.md'),
    path.join(root, 'SECURITY.md'),
    path.join(root, 'AGENTS.md'),
    path.join(root, '.github', 'PULL_REQUEST_TEMPLATE.md'),
  ];

  const brokenLinks = [];
  const escapedExtLinks = [];
  for (const mdFile of markdownFilesToAudit) {
    const cleanContent = stripMarkdownCodeBlocksAndSpans(fs.readFileSync(mdFile, 'utf8'));
    for (const extractedTarget of extractMarkdownLinkTargets(cleanContent)) {
      const rawTarget = extractedTarget.split('?')[0];
      if (!rawTarget || rawTarget.startsWith('#') || URI_SCHEME_RE.test(rawTarget)) {
        continue;
      }
      const target = rawTarget.startsWith('/')
        ? path.resolve(root, `.${rawTarget}`)
        : path.resolve(path.dirname(mdFile), rawTarget);
      if (rawTarget.includes('\\') || !existsExactCase(target)) {
        brokenLinks.push(`${path.relative(root, mdFile).replace(/\\/g, '/')} -> ${rawTarget}`);
      } else if (mdFile === extReadmePath || mdFile === extChangelogPath) {
        const relToExt = path.relative(extDir, target);
        if (!relToExt || relToExt.startsWith('..') || path.isAbsolute(relToExt) || rawTarget.startsWith('/')) {
          escapedExtLinks.push(`${path.relative(root, mdFile).replace(/\\/g, '/')} -> ${rawTarget}`);
        }
      }
    }
  }
  if (brokenLinks.length > 0) {
    throw new Error(`Broken or case-mismatched relative links: ${brokenLinks.join(', ')}`);
  }
  if (escapedExtLinks.length > 0) {
    throw new Error(
      `Packaged extension Markdown relative links must stay within packaged extension/ directory: ${escapedExtLinks.join(', ')}`,
    );
  }

  const rootLicensePath = path.join(root, 'LICENSE');
  const extLicensePath = path.join(extDir, 'LICENSE');
  if (!existsExactCase(rootLicensePath) || !existsExactCase(extLicensePath)) {
    throw new Error('Both LICENSE and extension/LICENSE must exist with exact casing');
  }
  const rootLicense = fs.readFileSync(rootLicensePath, 'utf8').replace(/\r\n/g, '\n');
  const extLicense = fs.readFileSync(extLicensePath, 'utf8').replace(/\r\n/g, '\n');
  if (rootLicense !== extLicense) {
    throw new Error('extension/LICENSE must stay synchronized with root LICENSE');
  }
  if (!rootLicense.includes('MIT License') || !rootLicense.includes('Permission is hereby granted, free of charge')) {
    throw new Error('LICENSE must contain standard MIT License text');
  }

  return {
    agentMarkdownFiles: allAgentFiles.length,
    auditedMarkdownFiles: markdownFilesToAudit.length,
    skillsCount: skillDirs.length,
  };
}

const isCliEntry =
  process.argv[1] && path.resolve(process.argv[1]) === __filename;

if (isCliEntry) {
  const cliArgs = process.argv.slice(2);
  const classifyModeIdx = cliArgs.indexOf('--classify-github-json');
  if (classifyModeIdx !== -1) {
    const mode = cliArgs[classifyModeIdx + 1] || '';
    const stdinRaw = fs.readFileSync(0, 'utf8');
    process.stdout.write(isGitHubApiPayloadPureDocs(stdinRaw, mode) ? 'true' : 'false');
    process.exit(0);
  }

  const summary = verifyDocsFastGate(defaultRepoRoot);
  console.log(
    `[verify-docs-fast-gate] PASSED (${summary.auditedMarkdownFiles} Markdown files, ${summary.skillsCount} skills, Dual-Changelog & Dual-License verified).`,
  );
}
