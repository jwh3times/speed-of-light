import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterEach, beforeEach, describe, test } from "node:test";

import { allowedLicenses, check, licenseAllowed, repositoryRoot } from "./check-vendored.mjs";

const AGENTS = `## What this is

Speed of Light is a tool. Licensed
AGPL-3.0-only. Don't add dependencies with incompatible licenses (MIT, Apache-2.0, BSD, MPL-2.0
and LGPL are fine).
`;
const ALLOWED = ["MIT", "Apache-2.0", "BSD", "MPL-2.0", "LGPL"];

const LIBRARY = "/* Copyright (c) 2025, Someone (MIT Licensed) */\nexport default 1;\n";
const sha256 = (text) => createHash("sha256").update(text).digest("hex");

function manifest(libraries) {
  return JSON.stringify({ libraries }, null, 2);
}

function entry({ license = "MIT", files = [{ path: "lib.js", sha256: sha256(LIBRARY) }] } = {}) {
  return { name: "lib", version: "1.0.0", license, source: "https://example.test/lib-1.0.0.tgz", files };
}

let dir;
let vendor;
beforeEach(() => {
  dir = mkdtempSync(path.join(tmpdir(), "check-vendored-"));
  vendor = path.join(dir, "vendor");
  mkdirSync(vendor);
  writeFileSync(path.join(dir, "AGENTS.md"), AGENTS);
  writeFileSync(path.join(vendor, "lib.js"), LIBRARY);
});
afterEach(() => rmSync(dir, { recursive: true, force: true }));

function run(libraries) {
  writeFileSync(path.join(vendor, "manifest.json"), manifest(libraries));
  return check({ vendorDir: vendor, agentsMd: path.join(dir, "AGENTS.md") });
}

describe("check", () => {
  test("passes when every file is listed with its hash and an allowed licence", () => {
    const result = run([entry()]);
    assert.deepEqual(result.problems, []);
    assert.equal(result.ok, true);
  });

  test("fails on a changed byte", () => {
    writeFileSync(path.join(vendor, "lib.js"), LIBRARY.replace("1;", "2;"));
    const result = run([entry()]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /lib\.js: its SHA-256 is [0-9a-f]{64}, but the manifest says/);
  });

  test("fails on a file the manifest doesn't list", () => {
    writeFileSync(path.join(vendor, "extra.js"), "export default 2;\n");
    const result = run([entry()]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /extra\.js is in the vendor folder but has no manifest entry/);
  });

  test("fails on an entry whose file isn't there", () => {
    rmSync(path.join(vendor, "lib.js"));
    const result = run([entry()]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /lib\.js is in the manifest but not in the vendor folder/);
  });

  test("fails on an incompatible licence", () => {
    const result = run([entry({ license: "GPL-3.0-only" })]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /lib 1\.0\.0: its licence GPL-3\.0-only isn't one AGENTS\.md allows/);
  });

  test("fails on an entry missing a field the manifest must record", () => {
    const { source: _, ...noSource } = entry();
    const result = run([noSource]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /lib: the manifest entry has no source/);
  });

  test("reports a malformed entry instead of throwing", () => {
    const result = run([entry({ files: "lib.js" }), null]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /lib: "files" must be a list of \{ path, sha256 \} entries/);
    assert.match(result.problems.join("\n"), /an entry in "libraries" isn't an object/);
  });

  test("reports a null file entry instead of throwing", () => {
    const result = run([entry({ files: [null] })]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /lib: "files" must be a list of \{ path, sha256 \} entries/);
  });

  test("counts an empty field as missing", () => {
    const result = run([{ ...entry(), source: "" }]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /lib: the manifest entry has no source/);
  });

  test("fails when AGENTS.md names a licence this script can't map to SPDX identifiers", () => {
    writeFileSync(path.join(dir, "AGENTS.md"), AGENTS.replace("and LGPL", ", ISC and LGPL"));
    const result = run([entry()]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /AGENTS\.md allows ISC/);
  });

  test("fails when AGENTS.md no longer states the allowed licences", () => {
    writeFileSync(path.join(dir, "AGENTS.md"), "# AGENTS.md\n\nNothing about licences here.\n");
    const result = run([entry()]);
    assert.equal(result.ok, false);
    assert.match(result.problems.join("\n"), /AGENTS\.md no longer lists the allowed licences/);
  });

  test("passes on the repository's own vendor folder", () => {
    const result = check();
    assert.deepEqual(result.problems, []);
  });
});

describe("allowedLicenses", () => {
  test("reads the list from AGENTS.md's sentence, across its line break", () => {
    assert.deepEqual(allowedLicenses(AGENTS), ALLOWED);
  });

  test("reads the sentence when a line breaks before the list", () => {
    const wrapped = AGENTS.replace("incompatible licenses (", "incompatible\nlicenses (");
    assert.deepEqual(allowedLicenses(wrapped), ALLOWED);
  });

  test("reads the repository's AGENTS.md", () => {
    assert.deepEqual(allowedLicenses(readFileSync(path.join(repositoryRoot, "AGENTS.md"), "utf8")), ALLOWED);
  });
});

describe("licenseAllowed", () => {
  for (const id of ["MIT", "Apache-2.0", "BSD-3-Clause", "BSD-2-Clause", "MPL-2.0", "LGPL-2.1-or-later"]) {
    test(`allows ${id}`, () => assert.equal(licenseAllowed(id, ALLOWED), true));
  }
  for (const id of [
    "GPL-3.0-only",
    "SSPL-1.0",
    "MITX",
    "Apache-1.1",
    "",
    // Named like an allowed licence, but incompatible with the AGPL.
    "BSD-4-Clause",
    "MPL-2.0-no-copyleft-exception",
    "MIT-advertising",
  ]) {
    test(`refuses ${JSON.stringify(id)}`, () => assert.equal(licenseAllowed(id, ALLOWED), false));
  }
  test("reads parentheses before OR", () => {
    assert.equal(licenseAllowed("(MIT OR BSD-3-Clause) AND GPL-3.0-only", ALLOWED), false);
    assert.equal(licenseAllowed("(MIT OR GPL-3.0-only) AND BSD-3-Clause", ALLOWED), true);
  });
  test("refuses an expression it can't read", () => {
    assert.equal(licenseAllowed("MIT OR", ALLOWED), false);
    assert.equal(licenseAllowed("(MIT", ALLOWED), false);
    assert.equal(licenseAllowed("(MIT X OR MIT", ALLOWED), false);
    assert.equal(licenseAllowed("MIT GPL-3.0-only", ALLOWED), false, "two licences with no operator");
  });
  test("refuses a licence with an exception", () => {
    assert.equal(licenseAllowed("MIT WITH Classpath-exception-2.0", ALLOWED), false);
  });
  test("allows a choice when one side is allowed", () => {
    assert.equal(licenseAllowed("GPL-2.0-only OR MIT", ALLOWED), true);
  });
  test("needs every part of a conjunction allowed", () => {
    assert.equal(licenseAllowed("MIT AND GPL-3.0-only", ALLOWED), false);
    assert.equal(licenseAllowed("MIT AND BSD-3-Clause", ALLOWED), true);
  });
});
