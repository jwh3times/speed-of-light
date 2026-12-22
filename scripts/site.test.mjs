import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";

const page = `<!doctype html><html><head>
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; base-uri 'none'; form-action 'none'; img-src 'self'; font-src 'self'; style-src 'self'; manifest-src 'self'; script-src https://static.cloudflareinsights.com/beacon.min.js; connect-src https://cloudflareinsights.com/cdn-cgi/rum">
<link rel="stylesheet" href="main.css">
</head><body>
<a href="https://github.com/jwh3times/speed-of-light/releases/latest">Download latest release</a>
<p>Compare with SHA256SUMS.txt</p>
<script type="module" src="https://static.cloudflareinsights.com/beacon.min.js"></script>
</body></html>`;

const hash = "0123456789abcdef".repeat(4);
const zip = "speed-of-light-v1.2.3-windows-x64.zip";
const checksum = `${hash}  ${zip}\r\n`;

function stampFixture(t, html = page, sums = checksum) {
  const dir = mkdtempSync(path.join(tmpdir(), "sol-stamp-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const input = path.join(dir, "index.html");
  const output = path.join(dir, "out.html");
  const checksumPath = path.join(dir, "SHA256SUMS.txt");
  writeFileSync(input, html);
  writeFileSync(output, "previous page");
  writeFileSync(checksumPath, sums);
  const run = (tag = "v1.2.3") => spawnSync(process.execPath,
    [path.join(import.meta.dirname, "site.mjs"), "stamp", tag, checksumPath, output, dir], { encoding: "utf8" });
  return { run, input, output };
}

test("stamp writes the release link, version and hash repeatably from the preview", (t) => {
  const { run, input, output } = stampFixture(t, page,
    `${hash}  notes.txt\n${checksum.replace(hash, hash.toUpperCase())}`);
  const expected = page.replace("latest release", "v1.2.3")
    .replace("releases/latest", `releases/download/v1.2.3/${zip}`)
    .replace("Compare with SHA256SUMS.txt", hash);
  for (let i = 0; i < 2; i++) {
    const result = run();
    assert.equal(result.status, 0, result.stderr);
    assert.equal(readFileSync(output, "utf8"), expected);
    assert.equal(readFileSync(input, "utf8"), page);
  }
});

function refusesStamp(t, html, sums, reason, tag) {
  const { run, input, output } = stampFixture(t, html, sums);
  const result = run(tag);
  assert.equal(result.status, 1);
  assert.match(result.stderr, reason);
  assert.equal(readFileSync(input, "utf8"), html);
  assert.equal(readFileSync(output, "utf8"), "previous page");
}

test("stamp requires exactly one valid Windows x64 ZIP for the requested release", (t) => {
  const other = checksum.replace("v1.2.3", "v1.2.4");
  for (const sums of ["", checksum.replace(zip, "notes.txt"), checksum + checksum,
    checksum + other, other, checksum.replace(hash, "z".repeat(64)), checksum.slice(1)]) {
    refusesStamp(t, page, sums, /exactly one.*windows-x64\.zip/);
  }
});

test("stamp requires each placeholder once and outside comments", (t) => {
  for (const marker of ["latest release", "https://github.com/jwh3times/speed-of-light/releases/latest",
    "Compare with SHA256SUMS.txt"]) {
    for (const replacement of ["", marker + marker, `<!-- ${marker} -->`, `<!-- ${marker} -->${marker}`]) {
      refusesStamp(t, page.replace(marker, replacement), checksum, /placeholder.*once/);
    }
  }
});

test("stamp accepts only three-part release tags even with a matching checksum", (t) => {
  for (const tag of ["1.2.3", "v1x2x3", "v1.2.3-beta", "other-v1.2.3"]) {
    refusesStamp(t, page, checksum.replace("v1.2.3", tag), /release tag/, tag);
  }
});

function check(t, files = {}) {
  const dir = mkdtempSync(path.join(tmpdir(), "sol-site-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const root = path.join(dir, "site");
  // An escaped reference can work in a local checkout but fail once only site/ is published.
  writeFileSync(path.join(dir, "outside.png"), "not deployed");
  for (const [name, data] of Object.entries({ "index.html": page, "main.css": "", ...files })) {
    const file = path.join(root, name);
    mkdirSync(path.dirname(file), { recursive: true });
    writeFileSync(file, data);
  }
  return spawnSync(process.execPath, [path.join(import.meta.dirname, "site.mjs"), "check", root], {
    encoding: "utf8",
  });
}

test("accepts a self-contained page with a release link and the analytics beacon", (t) => {
  const result = check(t, {
    "index.html": page + '<a href="#about">About</a><p id="about"></p><img srcset="logo.svg 1x">',
    "logo.svg": "<svg></svg>",
    "main.css": "@import 'styles/fonts.css';",
    "styles/fonts.css": "@font-face { src: url(../fonts/regular.ttf) }",
    "fonts/regular.ttf": "fixture",
    "fonts/OFL.txt": "licence",
    "icons/app.webmanifest": '{"icons":[{"src":"icon.png"}],"name":"Example"}',
    "icons/icon.png": "fixture",
  });
  assert.equal(result.status, 0, result.stderr);
});

function rejects(t, files, reason) {
  const result = check(t, files);
  assert.equal(result.status, 1);
  assert.match(result.stderr, reason);
}

test("names a missing local asset and its referring page", (t) => {
  rejects(t, { "index.html": page.replace("main.css", "missing.css") }, /index\.html.*missing\.css/);
});

test("ignores HTML comments without joining text across them", (t) => {
  const html = page.replace("<meta", '<!-- <img src="missing.png"> --><!--\nlatest release\n--><meta');
  const result = check(t, { "index.html": html });
  assert.equal(result.status, 0, result.stderr);
  rejects(t, { "index.html": page.replace("latest release", "lat<!-- note -->est release") },
    /index\.html.*version placeholder/);
});

test("rejects unterminated or nested HTML comments", (t) => {
  for (const comment of ["<!-- unfinished", "<!-- outer <!-- inner --> -->"]) {
    rejects(t, { "index.html": page + comment }, /index\.html.*HTML comment/);
  }
});

test("rejects a missing or wider content security policy", (t) => {
  for (const html of [
    page.replace(/<meta.*>/, ""),
    page.replace("img-src 'self'", "img-src *"),
    page.replace(/<meta.*>/, "<!-- $& -->"),
    page.replace(/<meta.*>/, '<link rel="stylesheet" href="main.css">$&'),
  ]) {
    rejects(t, { "index.html": html }, /index\.html.*CSP/);
  }
});

test("checks nested resources, including image candidates and embedded styles", (t) => {
  rejects(t, { "main.css": 'p{background:image-set("lost.png" 1x, "main.css" 2x)}' }, /main\.css.*lost.png/);
  rejects(t, { "main.css": 'p{background:image-set("main.css" 1x, "missing.png" 2x)}' }, /main\.css.*missing.png/);
  rejects(t, { "index.html": page + '<p style="background:url(//bad.example/p)">' }, /index\.html.*external/);
  rejects(t, { "picture.svg": '<svg><image href="https://example.com/a"/></svg>' }, /picture\.svg.*external/);
  rejects(t, { "index.html": page + '<img srcset="main.css 1x, missing.png 2x">' }, /index\.html.*missing.png/);
  rejects(t, { "index.html": page + '<style>p{background:url(//bad.example/p)}</style>' }, /index\.html.*external/);
  rejects(t, { "app.webmanifest": '{"icons":[],"start_url":"https://example.com"}' }, /app\.webmanifest.*external/);
});

test("each bundled font needs its own directory's licence, even if unused", (t) => {
  const fonts = { "fonts/one/a.ttf": "fixture", "fonts/one/OFL.txt": "licence", "fonts/two/b.woff2": "fixture" };
  rejects(t, fonts, /b\.woff2.*OFL\.txt/);
  rejects(t, { ...fonts, "fonts/two/OFL.txt": "" }, /b\.woff2.*OFL\.txt/);
  assert.equal(check(t, { ...fonts, "fonts/two/OFL.txt": "licence" }).status, 0);
});

test("resolves CSS, fragment and manifest references relative to their source", (t) => {
  rejects(t, { "main.css": "body { background: url(lost.png) }" }, /main\.css.*lost\.png/);
  rejects(t, { "main.css": "@import 'https://example.com/a';" }, /main\.css.*external/);
  rejects(t, { "main.css": "@font-face{src:url(https://example.org/f.ttf)}" }, /main\.css.*external/);
  rejects(t, { "icons/site.webmanifest": '{"icons":[{"src":"gone.png"}]}' }, /site\.webmanifest.*gone\.png/);
  rejects(t, { "index.html": page + '<a href="#unknown">Go</a>' }, /index\.html.*#unknown/);
  rejects(t, { "index.html": page + '<img src="../outside.png">' }, /index\.html.*outside/);
});

test("allows GitHub navigation and only the Cloudflare beacon as an external script", (t) => {
  const description = '<meta name="description" content="refresh">';
  const result = check(t, { "index.html": page.replace("</head>", description + "</head>") });
  assert.equal(result.status, 0, result.stderr);
  for (const tag of [
    "<a href='https://github.com.example.org'>Source</a>",
    "<img src=//cdn.example.org/image.jpg>",
    '<script src="https://github.com/script.js"></script>',
    '<script src="https://static.cloudflareinsights.com/other.js"></script>',
    '<link href="https://fonts.example.org/font.css" rel="stylesheet">',
    '<meta property="og:image" content="https://example.org/card.jpg">',
    '<meta http-equiv="refresh" content="0;url=https://example.org/">',
  ]) {
    rejects(t, { "index.html": page.replace("</head>", tag + "</head>") }, /index\.html.*external/);
  }
});

test("requires each release placeholder exactly once", (t) => {
  for (const marker of [
    "latest release",
    "https://github.com/jwh3times/speed-of-light/releases/latest",
    "Compare with SHA256SUMS.txt",
  ]) {
    for (const replacement of ["", marker + marker]) {
      rejects(t, { "index.html": page.replace(marker, replacement) }, /index\.html.*placeholder.*once/);
    }
  }
});
