#!/usr/bin/env node
// Import VS Code's built-in grammars, language data and default themes into Nuce.
// Node >= 20, no npm dependencies. See README.md.

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
const ASSETS = path.join(REPO_ROOT, "crates", "nuce-assets");
const DATA = path.join(ASSETS, "data");
const GENERATED_RS = path.join(ASSETS, "src", "generated.rs");
const TEST_DATA = path.join(REPO_ROOT, "crates", "nuce-syntax", "tests", "data");
const NOTICE = path.join(REPO_ROOT, "NOTICE");

const VSCODE_URL = "https://github.com/microsoft/vscode";
const TEXTMATE_URL = "https://github.com/microsoft/vscode-textmate";
const DEFAULT_TAG = "1.149.0";
// Pinned vscode-textmate commit (main at the time of the first import).
const DEFAULT_TEXTMATE_REF = "faa1ee7be53fde034b8154f3f4269da2af3bc06a";

const NOTICE_BEGIN = "BEGIN GENERATED SECTION: vscode-data (tools/import-vscodium; do not edit by hand)";
const NOTICE_END = "END GENERATED SECTION: vscode-data";

// ---------------------------------------------------------------------------------------------
// JSONC and plist parsing
// ---------------------------------------------------------------------------------------------

/** Strip comments and trailing commas from JSONC text, leaving strings untouched. */
export function stripJsonc(text) {
  if (text.charCodeAt(0) === 0xfeff) text = text.slice(1);
  let out = "";
  let i = 0;
  const n = text.length;
  while (i < n) {
    const c = text[i];
    if (c === '"') {
      let j = i + 1;
      while (j < n && text[j] !== '"') j += text[j] === "\\" ? 2 : 1;
      out += text.slice(i, j + 1);
      i = j + 1;
    } else if (c === "/" && text[i + 1] === "/") {
      while (i < n && text[i] !== "\n" && text[i] !== "\r") i++;
    } else if (c === "/" && text[i + 1] === "*") {
      const end = text.indexOf("*/", i + 2);
      i = end < 0 ? n : end + 2;
    } else if (c === ",") {
      // Drop the comma when the next significant token closes a container.
      let j = i + 1;
      for (;;) {
        while (j < n && /\s/.test(text[j])) j++;
        if (text[j] === "/" && text[j + 1] === "/") {
          while (j < n && text[j] !== "\n") j++;
        } else if (text[j] === "/" && text[j + 1] === "*") {
          const end = text.indexOf("*/", j + 2);
          j = end < 0 ? n : end + 2;
        } else break;
      }
      if (text[j] === "}" || text[j] === "]") {
        i++;
      } else {
        out += ",";
        i++;
      }
    } else {
      out += c;
      i++;
    }
  }
  return out;
}

export function parseJsonc(text, what = "JSONC") {
  try {
    return JSON.parse(stripJsonc(text));
  } catch (e) {
    throw new Error(`cannot parse ${what}: ${e.message}`);
  }
}

function xmlUnescape(s) {
  return s.replace(/&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);/g, (_, e) => {
    if (e[0] === "#") {
      const cp = e[1] === "x" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
      return String.fromCodePoint(cp);
    }
    return { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" }[e];
  });
}

/** Minimal XML property-list parser (dict, array, string, integer, real, true, false, data, date). */
export function parsePlist(xml) {
  const tokenRe = /<!--[\s\S]*?-->|<\?[\s\S]*?\?>|<!DOCTYPE[^>]*>|<!\[CDATA\[([\s\S]*?)\]\]>|<(\/?)([A-Za-z]+)(?:\s[^>]*?)?(\/?)>|([^<]+)/g;
  const root = { type: "root", children: [] };
  const stack = [root];
  let text = null; // text accumulated for the current leaf element
  let m;
  while ((m = tokenRe.exec(xml))) {
    if (m[0].startsWith("<!--") || m[0].startsWith("<?") || m[0].startsWith("<!DOCTYPE")) continue;
    if (m[1] !== undefined) {
      if (text !== null) text += m[1];
      continue;
    }
    if (m[5] !== undefined) {
      if (text !== null) text += xmlUnescape(m[5]);
      continue;
    }
    const closing = m[2] === "/";
    const tag = m[3];
    const selfClosing = m[4] === "/";
    if (!closing) {
      if (["dict", "array", "plist"].includes(tag)) {
        const node = { type: tag, children: [] };
        stack.push(node);
        if (selfClosing) closeNode();
      } else if (["true", "false"].includes(tag)) {
        stack[stack.length - 1].children.push({ type: "value", value: tag === "true" });
      } else if (selfClosing) {
        const v = tag === "string" || tag === "key" ? "" : tag;
        stack[stack.length - 1].children.push({ type: tag === "key" ? "key" : "value", value: v });
      } else {
        stack.push({ type: tag, children: [] });
        text = "";
      }
    } else if (["dict", "array", "plist"].includes(tag)) {
      closeNode();
    } else if (tag === "true" || tag === "false") {
      // `<true></true>`: the value was recorded by the opening tag.
    } else {
      const node = stack.pop();
      const parent = stack[stack.length - 1];
      const t = text;
      text = null;
      if (tag === "key") parent.children.push({ type: "key", value: t });
      else if (tag === "integer") parent.children.push({ type: "value", value: parseInt(t.trim(), 10) });
      else if (tag === "real") parent.children.push({ type: "value", value: parseFloat(t.trim()) });
      else parent.children.push({ type: "value", value: t }); // string, data, date
      void node;
    }
  }
  function closeNode() {
    const node = stack.pop();
    const parent = stack[stack.length - 1];
    let value;
    if (node.type === "array") value = node.children.map((c) => c.value);
    else if (node.type === "plist") value = node.children[0]?.value;
    else {
      value = {};
      for (let i = 0; i < node.children.length; i += 2) {
        if (node.children[i].type !== "key") throw new Error("plist: expected key in dict");
        value[node.children[i].value] = node.children[i + 1]?.value;
      }
    }
    parent.children.push({ type: "value", value });
  }
  if (stack.length !== 1) throw new Error("plist: unbalanced elements");
  const top = root.children[0];
  if (!top) throw new Error("plist: empty document");
  return top.value;
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

const readText = (p) => fs.readFileSync(p, "utf8");
const readJsonc = (p) => parseJsonc(readText(p), p);
const writeFileMkdir = (p, content) => {
  fs.mkdirSync(path.dirname(p), { recursive: true });
  fs.writeFileSync(p, content);
};
const minify = (v) => JSON.stringify(v);
const rel = (p) => path.relative(REPO_ROOT, p).split(path.sep).join("/");

function git(args, cwd) {
  return execFileSync("git", args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "inherit"] }).trim();
}

function copyDir(src, dst) {
  fs.rmSync(dst, { recursive: true, force: true });
  fs.mkdirSync(path.dirname(dst), { recursive: true });
  fs.cpSync(src, dst, { recursive: true });
}

function dirSize(dir) {
  let total = 0;
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    total += e.isDirectory() ? dirSize(p) : fs.statSync(p).size;
  }
  return total;
}

function listFiles(dir) {
  if (!fs.existsSync(dir)) return [];
  return fs
    .readdirSync(dir)
    .filter((f) => fs.statSync(path.join(dir, f)).isFile())
    .sort(cmp);
}

const cmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

// ---------------------------------------------------------------------------------------------
// generated.rs (also used by --check)
// ---------------------------------------------------------------------------------------------

function rustTable(name, doc, dir, files, keyOf) {
  const rows = [...files].sort((a, b) => cmp(keyOf(a), keyOf(b))).map((f) => `    (${JSON.stringify(keyOf(f))}, include_bytes!("../data/${dir}/${f}")),`);
  return `/// ${doc}\n#[rustfmt::skip]\npub static ${name}: &[(&str, &[u8])] = &[\n${rows.join("\n")}\n];\n`;
}

/** Derive src/generated.rs from the files currently under data/. */
export function deriveGenerated(dataDir = DATA) {
  const strip = (f) => f.replace(/\.json$/, "");
  const parts = [
    "// @generated by tools/import-vscodium/import.mjs. Do not edit by hand.\n" +
      "// Sorted by key (byte order), so lookups can binary-search.\n",
    rustTable("GRAMMARS", "Grammar files keyed by scope name.", "grammars", listFiles(path.join(dataDir, "grammars")), strip),
    rustTable(
      "LANGUAGE_CONFIGURATIONS",
      "Language configurations keyed by language id.",
      "language-configuration",
      listFiles(path.join(dataDir, "language-configuration")),
      strip,
    ),
    rustTable("THEMES", "Theme files keyed by file name.", "themes", listFiles(path.join(dataDir, "themes")), (f) => f),
    `/// \`languages.json\`.\n#[rustfmt::skip]\npub static LANGUAGES_JSON: &[u8] = include_bytes!("../data/languages.json");\n`,
    `/// \`themes.json\`.\n#[rustfmt::skip]\npub static THEMES_JSON: &[u8] = include_bytes!("../data/themes.json");\n`,
    `/// \`SOURCE\`.\n#[rustfmt::skip]\npub static SOURCE: &[u8] = include_bytes!("../data/SOURCE");\n`,
    `/// \`licenses.json\`.\n#[rustfmt::skip]\npub static LICENSES_JSON: &[u8] = include_bytes!("../data/licenses.json");\n`,
  ];
  return parts.join("\n");
}

function includedNames(rs) {
  const names = new Set();
  const re = /\(("[^"]*"), include_bytes!\("([^"]+)"\)\)|include_bytes!\("([^"]+)"\)/g;
  let m;
  while ((m = re.exec(rs))) names.add(m[2] ?? m[3]);
  return names;
}

/** Compare a generated.rs with the data directory. Returns {ok, lines}. */
export function checkIndex(dataDir = DATA, generatedRs = GENERATED_RS) {
  const want = deriveGenerated(dataDir);
  const have = fs.existsSync(generatedRs) ? readText(generatedRs) : "";
  if (want === have) return { ok: true, lines: ["generated.rs matches data/"] };
  const a = includedNames(have);
  const b = includedNames(want);
  const lines = [
    "generated.rs differs from data/",
    ...[...b].filter((x) => !a.has(x)).map((x) => `  missing from generated.rs: ${x}`),
    ...[...a].filter((x) => !b.has(x)).map((x) => `  listed in generated.rs but not in data/: ${x}`),
  ];
  if (lines.length === 1) lines.push("  (same file set, different content or order)");
  return { ok: false, lines };
}

function check() {
  const r = checkIndex();
  for (const l of r.lines) (r.ok ? console.log : console.error)(`import-vscodium --check: ${l}`);
  return r.ok ? 0 : 1;
}

// ---------------------------------------------------------------------------------------------
// Licenses
// ---------------------------------------------------------------------------------------------

// Which cgmanifest registration(s) provide a grammar, where an extension has several. Keyed by
// "<extension>/<grammar file name>". Derived from each extension's build/update-grammar script.
// A string is the sole upstream; an array lists the primary upstream first, then upstreams the grammar
// is also derived from; `null` means VS Code's own grammar (MIT, Microsoft).
const GRAMMAR_UPSTREAM = {
  "cpp/c.tmLanguage.json": "jeff-hykin/better-c-syntax",
  "cpp/cpp.tmLanguage.json": "jeff-hykin/better-cpp-syntax",
  "cpp/cpp.embedded.macro.tmLanguage.json": "jeff-hykin/better-cpp-syntax",
  "cpp/cuda-cpp.tmLanguage.json": "NVIDIA/cuda-cpp-grammar",
  "cpp/platform.tmLanguage.json": "textmate/c.tmbundle",
  "git-base/git-commit.tmLanguage.json": "walles/git-commit-message-plus",
  "git-base/git-rebase.tmLanguage.json": "textmate/git.tmbundle",
  "git-base/ignore.tmLanguage.json": null,
  "javascript/Regular Expressions (JavaScript).tmLanguage": "textmate/javascript.tmbundle",
  "javascript/JavaScript.tmLanguage.json": "microsoft/TypeScript-TmLanguage",
  "javascript/JavaScriptReact.tmLanguage.json": "microsoft/TypeScript-TmLanguage",
  "json/snippets.tmLanguage.json": "jeff-hykin/better-snippet-syntax",
  "json/JSON.tmLanguage.json": "microsoft/vscode-JSON.tmLanguage",
  "json/JSONC.tmLanguage.json": "microsoft/vscode-JSON.tmLanguage",
  "json/JSONL.tmLanguage.json": "microsoft/vscode-JSON.tmLanguage",
  "markdown-basics/markdown.tmLanguage.json": ["microsoft/vscode-markdown-tm-grammar", "textmate/markdown.tmbundle"],
  "objective-c/objective-c.tmLanguage.json": "jeff-hykin/better-objc-syntax",
  "objective-c/objective-c++.tmLanguage.json": "jeff-hykin/better-objcpp-syntax",
  "swift/swift.tmLanguage.json": "jtbandes/swift-tmlanguage",
};

const MICROSOFT = {
  source: "https://github.com/microsoft/vscode",
  license: "MIT",
  copyright: "Copyright (c) Microsoft Corporation",
  commit: "",
};

function registrationInfo(reg) {
  const c = reg.component ?? {};
  const name = c.git?.name ?? c.other?.name ?? "";
  const source = c.git?.repositoryUrl ?? c.other?.downloadUrl ?? c.git?.name ?? "";
  let license = reg.license;
  if (license && typeof license === "object") license = license.type;
  const d = reg.licenseDetail;
  const detail = Array.isArray(d) ? d : typeof d === "string" ? d.split("\n") : [];
  const copyright = detail.find((l) => typeof l === "string" && /copyright/i.test(l)) ?? "";
  return {
    name,
    source,
    license: license || "",
    copyright: copyright.trim(),
    commit: c.git?.commitHash ?? "",
    detailText: detail.join("\n").trim(),
  };
}

/** Upstream registrations for a grammar: array of {name, source, license, copyright, commit, detailText}. */
function upstreamsFor(extDir, fileName, warn) {
  const key = `${path.basename(extDir)}/${fileName}`;
  const mapped = GRAMMAR_UPSTREAM[key];
  if (mapped === null) return [];
  const cg = path.join(extDir, "cgmanifest.json");
  if (!fs.existsSync(cg)) return [];
  const regs = (readJsonc(cg).registrations ?? []).map(registrationInfo);
  if (!regs.length) return [];
  let names = mapped === undefined ? undefined : [].concat(mapped);
  let out;
  if (names) out = names.map((n) => regs.find((r) => r.name === n)).filter(Boolean);
  else if (regs.length === 1) out = [regs[0]];
  if (!out || !out.length) {
    out = [regs[0]];
    warn(`no unambiguous cgmanifest entry for ${key}; using ${regs[0].name}`);
  }
  return out.filter((r) => r.license);
}

const slug = (s) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");

const rawCache = new Map();
/** Fetch a raw file from a GitHub repository at a commit, or null. */
async function fetchRaw(repoUrl, commit, names) {
  const m = /^https:\/\/github\.com\/([^/]+)\/([^/#]+?)(?:\.git)?\/?$/.exec(repoUrl);
  if (!m || !commit) return null;
  for (const name of names) {
    const url = `https://raw.githubusercontent.com/${m[1]}/${m[2]}/${commit}/${name}`;
    if (!rawCache.has(url)) {
      rawCache.set(
        url,
        fetch(url).then(async (r) => {
          if (r.ok) return await r.text();
          if (r.status === 404) return null;
          throw new Error(`fetching ${url}: HTTP ${r.status}`);
        }),
      );
    }
    const text = await rawCache.get(url);
    if (text && text.trim()) return text;
  }
  return null;
}

const LICENSE_NAMES = ["LICENSE", "LICENSE.md", "LICENSE.txt", "LICENSE.markdown", "License.txt", "COPYING", "LICENCE"];

function ownerOf(source) {
  const m = /^https?:\/\/(?:www\.)?github\.com\/([^/]+)\//.exec(source);
  return m ? m[1] : source.replace(/^https?:\/\//, "").split("/")[0];
}

/** Resolve one upstream to a licenses.json entry fragment. */
// A real copyright notice line, not prose such as "copyright license to reproduce ...".
const NOTICE_LINE = /^(?:copyright\s+(?:\(c\)|©|\d{4})|\(c\)\s*\d{4}|©)/i;

async function resolveUpstream(u, warn) {
  let copyright = u.copyright;
  if (!copyright) {
    const text = await fetchRaw(u.source, u.commit, LICENSE_NAMES);
    const line = text
      ?.split("\n")
      .map((l) => l.trim().replace(/^>\s*/, ""))
      .find((l) => NOTICE_LINE.test(l));
    copyright = line ?? "";
    // A notice with a year but no holder (e.g. "Copyright (c) 2015"): name the upstream owner.
    if (copyright && !/[A-Za-z]/.test(copyright.replace(/copyright|\(c\)|present/gi, ""))) {
      copyright = `${copyright.replace(/[\s.,]+$/, "")} ${ownerOf(u.source)} and contributors`;
    }
  }
  if (!copyright) {
    copyright = `Copyright (c) ${ownerOf(u.source)} and contributors`;
    warn(`no copyright notice found for ${u.name}; using the generic line`);
  }
  return { source: u.source, license: u.license, copyright };
}

async function licenseEntry(scopeName, file, extDir, srcName, warn) {
  const ups = await Promise.all(upstreamsFor(extDir, srcName, warn).map((u) => resolveUpstream(u, warn)));
  const [primary, ...derived] = ups.length ? ups : [{ source: MICROSOFT.source, license: MICROSOFT.license, copyright: MICROSOFT.copyright }];
  const entry = { scopeName, file, ...primary, license_file: `licenses/${slug(primary.license)}.txt` };
  if (derived.length) entry.derived_from = derived.map((d) => ({ ...d, license_file: `licenses/${slug(d.license)}.txt` }));
  return { entry, upstreams: upstreamsFor(extDir, srcName, () => {}) };
}

const MIT_TEXT = `MIT License

Copyright notices: see the per-grammar lines in NOTICE and licenses.json.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES
OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
`;

/**
 * Write data/licenses/<slug>.txt for every license in `entries`, and NOTICE-<slug>.txt for upstream
 * NOTICE content required by Apache-2.0. `allUpstreams` is every registration used by any grammar.
 */
/** Shared license texts carry no single holder's notice; holders are listed per grammar in NOTICE. */
function stripLeadingCopyright(text) {
  const lines = text.split("\n");
  while (lines.length && (!lines[0].trim() || /^(>\s*)?(copyright|\(c\)|©)/i.test(lines[0].trim()))) lines.shift();
  return lines.join("\n").trim();
}

async function writeLicenseTexts(entries, allUpstreams, warn) {
  const names = new Set();
  for (const e of entries) {
    names.add(e.license);
    for (const d of e.derived_from ?? []) names.add(d.license);
  }
  const files = [];
  for (const name of [...names].sort(cmp)) {
    let text = "";
    if (/^MIT( License)?$/.test(name)) text = MIT_TEXT;
    else {
      const candidates = allUpstreams.filter((u) => u.license === name);
      const withDetail = candidates.find((u) => u.detailText.length > 300);
      if (withDetail) text = stripLeadingCopyright(withDetail.detailText) + "\n";
      else {
        for (const u of candidates) {
          const t = await fetchRaw(u.source, u.commit, LICENSE_NAMES);
          if (t) {
            text = stripLeadingCopyright(t);
            break;
          }
        }
      }
      if (/apache/i.test(name)) {
        for (const u of candidates) {
          const n = await fetchRaw(u.source, u.commit, ["NOTICE", "NOTICE.md", "NOTICE.txt"]);
          if (n) {
            const f = `licenses/NOTICE-${slug(u.name)}.txt`;
            writeFileMkdir(path.join(DATA, f), n);
            files.push({ file: f, what: `upstream NOTICE of ${u.name} (${name})` });
          } else warn(`Apache-2.0 upstream ${u.name} has no NOTICE file at its pinned commit`);
        }
      }
    }
    if (!text.trim()) throw new Error(`no license text found for ${name}`);
    const f = `licenses/${slug(name)}.txt`;
    writeFileMkdir(path.join(DATA, f), text);
    files.push({ file: f, what: `${name} license text` });
  }
  return files;
}

// ---------------------------------------------------------------------------------------------
// NOTICE section
// ---------------------------------------------------------------------------------------------

function noticeSection(source, licenses, licenseFiles) {
  const byLicense = new Map();
  for (const l of licenses) {
    if (!byLicense.has(l.license)) byLicense.set(l.license, []);
    byLicense.get(l.license).push(l);
  }
  const lines = [
    NOTICE_BEGIN,
    "",
    "VS Code built-in grammars, language data and themes",
    "---------------------------------------------------",
    `Vendored from the built-in extensions folder of VS Code ${source.tag} (commit ${source.commit}),`,
    "https://github.com/microsoft/vscode (MIT License, Copyright (c) Microsoft Corporation), under",
    "crates/nuce-assets/data/. Grammars are unmodified apart from plist-to-JSON conversion and",
    "minification; language configurations and themes apart from JSONC-to-JSON normalization.",
    "Embedded in the binary by the nuce-assets crate. Test data under crates/nuce-syntax/tests/data/",
    "comes from VS Code and vscode-textmate (MIT, Copyright (c) Microsoft Corporation) and is not",
    "shipped in release binaries. Each grammar's upstream, license and copyright are recorded in",
    "crates/nuce-assets/data/licenses.json. Full license texts and required upstream notices:",
    "",
    ...licenseFiles.map((f) => `- crates/nuce-assets/data/${f.file} (${f.what})`),
    "",
    "Grammars by license:",
  ];
  for (const license of [...byLicense.keys()].sort(cmp)) {
    const items = byLicense.get(license).sort((a, b) => cmp(a.scopeName, b.scopeName));
    lines.push("", `License: ${license} (${items.length} grammar${items.length === 1 ? "" : "s"})`);
    for (const it of items) {
      lines.push(`- ${it.scopeName}: ${it.source}; ${it.copyright}`);
      for (const d of it.derived_from ?? []) {
        lines.push(`    derived from: ${d.source} (${d.license}); ${d.copyright}`);
      }
    }
  }
  lines.push("", NOTICE_END);
  return lines.join("\n");
}

function writeNotice(section) {
  let text = fs.existsSync(NOTICE) ? readText(NOTICE) : "";
  const b = text.indexOf(NOTICE_BEGIN);
  const e = text.indexOf(NOTICE_END);
  if (b >= 0 && e > b) {
    text = text.slice(0, b) + section + text.slice(e + NOTICE_END.length);
  } else {
    text = text.replace(/\n*$/, "\n\n") + section + "\n";
  }
  fs.writeFileSync(NOTICE, text);
}

// ---------------------------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------------------------

function parseArgs(argv) {
  const opts = { tag: DEFAULT_TAG, textmateRef: DEFAULT_TEXTMATE_REF, check: false };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const val = () => {
      if (i + 1 >= argv.length) throw new Error(`${a} needs a value`);
      return argv[++i];
    };
    if (a === "--check") opts.check = true;
    else if (a === "--tag") opts.tag = val();
    else if (a === "--textmate-ref") opts.textmateRef = val();
    else if (a === "--vscode-dir") opts.vscodeDir = path.resolve(val());
    else if (a === "--textmate-dir") opts.textmateDir = path.resolve(val());
    else if (a === "--help" || a === "-h") {
      console.log(
        "usage: import.mjs [--check] [--tag TAG] [--textmate-ref SHA] [--vscode-dir DIR --textmate-dir DIR]\n" +
          "  --check          offline: verify src/generated.rs matches data/\n" +
          "  --vscode-dir     use an existing sparse VS Code checkout (with extensions/) instead of cloning\n" +
          "  --textmate-dir   use an existing vscode-textmate checkout instead of cloning",
      );
      process.exit(0);
    } else throw new Error(`unknown argument ${a}`);
  }
  return opts;
}

function cloneVscode(tag, tmp) {
  const dir = path.join(tmp, "vscode");
  git(["clone", "--quiet", "--depth", "1", "--branch", tag, "--filter=blob:none", "--sparse", VSCODE_URL, dir]);
  git(["sparse-checkout", "set", "extensions"], dir);
  return dir;
}

function cloneTextmate(ref, tmp) {
  const dir = path.join(tmp, "vscode-textmate");
  fs.mkdirSync(dir);
  git(["init", "--quiet"], dir);
  git(["remote", "add", "origin", TEXTMATE_URL], dir);
  git(["sparse-checkout", "set", "test-cases"], dir);
  git(["fetch", "--quiet", "--depth", "1", "--filter=blob:none", "origin", ref], dir);
  git(["checkout", "--quiet", "FETCH_HEAD"], dir);
  return dir;
}

async function importAll(opts) {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "import-vscodium-"));
  try {
    const vscodeDir = opts.vscodeDir ?? cloneVscode(opts.tag, tmp);
    const textmateDir = opts.textmateDir ?? cloneTextmate(opts.textmateRef, tmp);
    const vscodeCommit = git(["rev-parse", "HEAD"], vscodeDir);
    const textmateCommit = git(["rev-parse", "HEAD"], textmateDir);
    const extRoot = path.join(vscodeDir, "extensions");
    const warnings = [];
    const warn = (m) => warnings.push(m);

    fs.rmSync(DATA, { recursive: true, force: true });

    const languages = [];
    const grammars = [];
    const configByLang = new Map(); // language id -> absolute path of its configuration
    const grammarFiles = new Map(); // scopeName -> {file, extDir, srcName}

    const extDirs = fs
      .readdirSync(extRoot, { withFileTypes: true })
      .filter((d) => d.isDirectory())
      .map((d) => d.name)
      .sort(cmp);

    for (const ext of extDirs) {
      const extDir = path.join(extRoot, ext);
      const pkgPath = path.join(extDir, "package.json");
      if (!fs.existsSync(pkgPath)) continue;
      const contributes = readJsonc(pkgPath).contributes ?? {};

      for (const lang of contributes.languages ?? []) {
        const entry = {};
        for (const k of ["id", "aliases", "extensions", "filenames", "filenamePatterns", "firstLine", "configuration"]) {
          if (lang[k] !== undefined) entry[k] = lang[k];
        }
        languages.push(entry);
        if (lang.configuration) configByLang.set(lang.id, path.join(extDir, lang.configuration));
      }

      for (const g of contributes.grammars ?? []) {
        const src = path.join(extDir, g.path);
        const raw = readText(src);
        const grammar = g.path.endsWith(".tmLanguage") || g.path.endsWith(".plist") ? parsePlist(raw) : parseJsonc(raw, src);
        if (grammar.scopeName !== g.scopeName) {
          throw new Error(`${src}: top-level scopeName ${grammar.scopeName} != contributed ${g.scopeName}`);
        }
        if (/[\\/:*?"<>|]/.test(g.scopeName)) throw new Error(`scope name unusable as a file name: ${g.scopeName}`);
        const file = `${g.scopeName}.json`;
        if (grammarFiles.has(g.scopeName)) {
          if (grammarFiles.get(g.scopeName).src !== src) {
            throw new Error(`scope ${g.scopeName} is contributed by two different files`);
          }
        } else {
          writeFileMkdir(path.join(DATA, "grammars", file), minify(grammar));
          grammarFiles.set(g.scopeName, { file, extDir, srcName: path.basename(g.path), src });
        }
        const entry = {};
        for (const k of [
          "language",
          "scopeName",
          "path",
          "embeddedLanguages",
          "tokenTypes",
          "injectTo",
          "balancedBracketScopes",
          "unbalancedBracketScopes",
        ]) {
          if (g[k] !== undefined) entry[k] = g[k];
        }
        grammars.push(entry);
      }
    }

    writeFileMkdir(path.join(DATA, "languages.json"), minify({ languages, grammars }));

    for (const [id, p] of [...configByLang].sort((a, b) => cmp(a[0], b[0]))) {
      writeFileMkdir(path.join(DATA, "language-configuration", `${id}.json`), minify(readJsonc(p)));
    }

    // Themes (theme-defaults).
    const themeExt = path.join(extRoot, "theme-defaults");
    const themePkg = readJsonc(path.join(themeExt, "package.json"));
    const nlsPath = path.join(themeExt, "package.nls.json");
    const nls = fs.existsSync(nlsPath) ? readJsonc(nlsPath) : {};
    const themes = [];
    for (const t of themePkg.contributes.themes) {
      const file = path.basename(t.path);
      const label = /^%(.+)%$/.test(t.label ?? "") ? (nls[t.label.slice(1, -1)] ?? t.id) : (t.label ?? t.id);
      themes.push({ id: t.id, label, uiTheme: t.uiTheme, path: file });
      writeFileMkdir(path.join(DATA, "themes", file), minify(readJsonc(path.join(themeExt, t.path))));
    }
    // Make sure every `include` resolves to a vendored theme file.
    for (const f of listFiles(path.join(DATA, "themes"))) {
      const inc = JSON.parse(readText(path.join(DATA, "themes", f))).include;
      if (inc && !fs.existsSync(path.join(DATA, "themes", path.basename(inc)))) {
        throw new Error(`theme ${f} includes ${inc}, which is not vendored`);
      }
    }
    writeFileMkdir(path.join(DATA, "themes.json"), minify(themes));

    // Licenses.
    fs.rmSync(path.join(DATA, "licenses"), { recursive: true, force: true });
    const licenses = [];
    const allUpstreams = [];
    for (const [scopeName, g] of [...grammarFiles.entries()].sort((a, b) => cmp(a[0], b[0]))) {
      const r = await licenseEntry(scopeName, g.file, g.extDir, g.srcName, warn);
      licenses.push(r.entry);
      allUpstreams.push(...r.upstreams);
    }
    writeFileMkdir(path.join(DATA, "licenses.json"), JSON.stringify(licenses, null, 1) + "\n");
    const licenseFiles = await writeLicenseTexts(licenses, allUpstreams, warn);

    // SOURCE.
    const today = new Date().toISOString().slice(0, 10);
    writeFileMkdir(
      path.join(DATA, "SOURCE"),
      [
        `vscode_repository: ${VSCODE_URL}`,
        `vscode_tag: ${opts.tag}`,
        `vscode_commit: ${vscodeCommit}`,
        `vscode_textmate_repository: ${TEXTMATE_URL}`,
        `vscode_textmate_commit: ${textmateCommit}`,
        `imported: ${today}`,
        "",
      ].join("\n"),
    );

    writeFileMkdir(GENERATED_RS, deriveGenerated());

    // Test data (not embedded).
    const colorize = path.join(extRoot, "vscode-colorize-tests", "test");
    copyDir(path.join(colorize, "colorize-fixtures"), path.join(TEST_DATA, "colorize", "fixtures"));
    copyDir(path.join(colorize, "colorize-results"), path.join(TEST_DATA, "colorize", "results"));
    copyDir(path.join(textmateDir, "test-cases", "first-mate"), path.join(TEST_DATA, "first-mate", "first-mate"));
    copyDir(path.join(textmateDir, "test-cases", "suite1"), path.join(TEST_DATA, "first-mate", "suite1"));

    writeNotice(noticeSection({ tag: opts.tag, commit: vscodeCommit }, licenses, licenseFiles));

    const tally = {};
    for (const l of licenses) tally[l.license] = (tally[l.license] ?? 0) + 1;
    console.log(`grammars: ${grammarFiles.size} files, ${dirSize(path.join(DATA, "grammars"))} bytes`);
    console.log(`data/ total: ${dirSize(DATA)} bytes; test data: ${dirSize(TEST_DATA)} bytes`);
    console.log("license tally:", JSON.stringify(tally));
    for (const w of warnings) console.warn("warning: " + w);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    const opts = parseArgs(process.argv.slice(2));
    if (opts.check) process.exit(check());
    await importAll(opts);
  } catch (e) {
    console.error("import-vscodium: " + (e.stack ?? e));
    process.exit(2);
  }
}
