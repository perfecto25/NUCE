// Tests for the import tool. Run with `node --test tools/import-vscodium/`.
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { checkIndex, parseJsonc, parsePlist } from "./import.mjs";

const ASSETS = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "crates", "nuce-assets");

// spec: assets/vendored-vs-code-language-and-theme-data
test("check passes on the committed data and names an extra and a missing file otherwise", () => {
  assert.equal(checkIndex(path.join(ASSETS, "data"), path.join(ASSETS, "src", "generated.rs")).ok, true);

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "import-check-"));
  try {
    const data = path.join(tmp, "data");
    fs.mkdirSync(data);
    for (const d of ["grammars", "language-configuration", "themes"]) {
      fs.cpSync(path.join(ASSETS, "data", d), path.join(data, d), { recursive: true });
    }
    fs.writeFileSync(path.join(data, "grammars", "source.extra.json"), "{}");
    fs.rmSync(path.join(data, "themes", "dark_vs.json"));
    const r = checkIndex(data, path.join(ASSETS, "src", "generated.rs"));
    assert.equal(r.ok, false);
    const out = r.lines.join("\n");
    assert.match(out, /source\.extra\.json/);
    assert.match(out, /dark_vs\.json/);
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
});

test("JSONC normalization keeps strings and drops comments and trailing commas", () => {
  const v = parseJsonc('{ // c\n "a": "http://x//y", /* b */ "b": [1,2,], "c": "q\\"/*",\n}');
  assert.deepEqual(v, { a: "http://x//y", b: [1, 2], c: 'q"/*' });
});

test("plist parser handles dicts, arrays, booleans and open/close boolean tags", () => {
  const v = parsePlist(
    '<?xml version="1.0"?><plist version="1.0"><dict><key>a</key><string>x &amp; y</string>' +
      "<key>b</key><true></true><key>c</key><false/><key>d</key><array><integer>3</integer></array></dict></plist>",
  );
  assert.deepEqual(v, { a: "x & y", b: true, c: false, d: [3] });
});
