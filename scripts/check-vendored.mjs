#!/usr/bin/env node
// Checks the GUI frontend's vendored libraries (ADR 0005) against their manifest. This script
// belongs to this repository; it is not one of the canonical jwh3times/skills scripts.
//
//   node scripts/check-vendored.mjs
//
// `crates/sol-gui/ui/vendor/manifest.json` lists each library: its name, version, licence (an SPDX
// expression), source URL, and each file taken from it with the SHA-256 of its bytes. This fails
// when a file's bytes differ from its hash, when a file in the folder has no entry or an entry has
// no file, or when a licence isn't one AGENTS.md allows. The allowed list is read from AGENTS.md's
// own sentence ("incompatible licenses (MIT, ... are fine)"), so the two can't drift. CI's
// `agents` job runs it.

import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export const repositoryRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

const MANIFEST = "manifest.json";
const FIELDS = ["name", "version", "license", "source", "files"];

/** The licences AGENTS.md allows, as it names them, or null when it no longer says. */
export function allowedLicenses(agentsMd) {
  const text = agentsMd.replace(/\s+/g, " ");
  const found = /incompatible licen[cs]es \(([^)]*?) are fine\)/.exec(text);
  if (!found) return null;
  return found[1]
    .split(/,\s*|\s+and\s+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

/**
 * The SPDX identifiers each name in AGENTS.md's list stands for. Exact identifiers only: some
 * licences share a name's prefix but not its compatibility (BSD-4-Clause's advertising clause,
 * MPL-2.0-no-copyleft-exception), so a prefix never allows anything.
 */
const SPDX = {
  MIT: ["MIT", "MIT-0"],
  "Apache-2.0": ["Apache-2.0"],
  BSD: ["0BSD", "BSD-2-Clause", "BSD-3-Clause"],
  "MPL-2.0": ["MPL-2.0"],
  LGPL: ["LGPL-2.1-only", "LGPL-2.1-or-later", "LGPL-3.0-only", "LGPL-3.0-or-later"],
};

/**
 * Whether the SPDX expression `expression` is allowed by `allowed`, AGENTS.md's names: one side of
 * an `OR` must be, and both sides of an `AND`, with `AND` binding tighter and parentheses first.
 * An expression it can't read, or one with `WITH` (an exception), is refused.
 */
export function licenseAllowed(expression, allowed) {
  const ids = new Set(allowed.flatMap((name) => SPDX[name] ?? []));
  const tokens = expression.match(/\(|\)|[^\s()]+/g) ?? [];
  let at = 0;
  const peek = () => tokens[at];
  // Each returns whether its part is allowed, or null when the expression doesn't parse.
  const either = () => {
    let ok = both();
    while (ok !== null && peek() === "OR") {
      at += 1;
      const right = both();
      ok = right === null ? null : ok || right;
    }
    return ok;
  };
  const both = () => {
    let ok = one();
    while (ok !== null && peek() === "AND") {
      at += 1;
      const right = one();
      ok = right === null ? null : ok && right;
    }
    return ok;
  };
  const one = () => {
    const token = tokens[at];
    at += 1;
    if (token === "(") {
      const ok = either();
      if (tokens[at] !== ")") return null;
      at += 1;
      return ok;
    }
    if (token === undefined || ["AND", "OR", "WITH", ")"].includes(token)) return null;
    if (peek() === "WITH") return null;
    return ids.has(token);
  };
  const ok = either();
  return ok === true && at === tokens.length;
}

/** Every file under `dir`, as a path relative to it with forward slashes. */
function filesUnder(dir, prefix = "") {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const relative = prefix ? `${prefix}/${e.name}` : e.name;
    return e.isDirectory() ? filesUnder(path.join(dir, e.name), relative) : [relative];
  });
}

export function check({
  vendorDir = path.join(repositoryRoot, "crates", "sol-gui", "ui", "vendor"),
  agentsMd = path.join(repositoryRoot, "AGENTS.md"),
} = {}) {
  const problems = [];
  const allowed = allowedLicenses(readFileSync(agentsMd, "utf8"));
  if (allowed === null) {
    problems.push(
      "AGENTS.md no longer lists the allowed licences as \"incompatible licenses (..., ... are fine)\": update this script to read where it says them now.",
    );
  }

  let manifest;
  try {
    manifest = JSON.parse(readFileSync(path.join(vendorDir, MANIFEST), "utf8"));
  } catch (e) {
    return finish([...problems, `${MANIFEST} can't be read: ${e.message}`]);
  }
  const libraries = Array.isArray(manifest.libraries) ? manifest.libraries : [];
  if (!Array.isArray(manifest.libraries)) problems.push(`${MANIFEST} has no "libraries" list.`);

  if (allowed !== null) {
    for (const name of allowed.filter((n) => !(n in SPDX))) {
      problems.push(
        `AGENTS.md allows ${name}, which this script can't map to SPDX identifiers: add it to SPDX here.`,
      );
    }
  }

  const listed = new Set();
  for (const lib of libraries) {
    if (lib === null || typeof lib !== "object") {
      problems.push(`an entry in "libraries" isn't an object.`);
      continue;
    }
    const label = lib.name ?? "(unnamed)";
    const missing = FIELDS.filter((f) => lib[f] === undefined || lib[f] === "");
    for (const f of missing) problems.push(`${label}: the manifest entry has no ${f}.`);
    if (missing.length > 0) continue;
    if (!Array.isArray(lib.files) || lib.files.some((f) => f === null || typeof f !== "object")) {
      problems.push(`${label}: "files" must be a list of { path, sha256 } entries.`);
      continue;
    }
    if (allowed !== null && !licenseAllowed(String(lib.license), allowed)) {
      problems.push(
        `${label} ${lib.version}: its licence ${lib.license} isn't one AGENTS.md allows (${allowed.join(", ")}).`,
      );
    }
    for (const file of lib.files) {
      if (!file.path || !file.sha256) {
        problems.push(`${label}: a file entry needs a path and a sha256.`);
        continue;
      }
      listed.add(file.path);
      const where = path.join(vendorDir, ...file.path.split("/"));
      if (!existsSync(where)) {
        problems.push(`${file.path} is in the manifest but not in the vendor folder.`);
        continue;
      }
      const actual = createHash("sha256").update(readFileSync(where)).digest("hex");
      if (actual !== file.sha256.toLowerCase()) {
        problems.push(
          `${file.path}: its SHA-256 is ${actual}, but the manifest says ${file.sha256}. Vendored files keep their bytes as published; take the file again from ${lib.source}.`,
        );
      }
    }
  }

  for (const file of filesUnder(vendorDir)) {
    if (file !== MANIFEST && !listed.has(file)) {
      problems.push(`${file} is in the vendor folder but has no manifest entry.`);
    }
  }
  return finish(problems, libraries.length);
}

function finish(problems, count = 0) {
  return problems.length === 0
    ? { ok: true, problems, message: `${count} vendored ${count === 1 ? "library matches" : "libraries match"} the manifest.` }
    : { ok: false, problems, message: problems.join("\n") };
}

export function main() {
  const result = check();
  (result.ok ? console.log : console.error)(result.message);
  return result.ok ? 0 : 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main();
}
