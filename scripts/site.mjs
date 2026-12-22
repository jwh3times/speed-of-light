// node scripts/site.mjs check [site directory]
// node scripts/site.mjs stamp TAG CHECKSUMS OUTPUT [site directory]
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";

const policy = "default-src 'none'; base-uri 'none'; form-action 'none'; img-src 'self'; font-src 'self'; style-src 'self'; manifest-src 'self'; script-src https://static.cloudflareinsights.com/beacon.min.js; connect-src https://cloudflareinsights.com/cdn-cgi/rum";

// Each fallback is itself the literal text the release job will replace.
const placeholders = {
  version: "latest release",
  zip: "https://github.com/jwh3times/speed-of-light/releases/latest",
  sha256: "Compare with SHA256SUMS.txt",
};

const beacon = "https://static.cloudflareinsights.com/beacon.min.js";

function checkRef(root, file, ref, kind) {
  if (kind === "a" && ref.startsWith("https://github.com/")) return;
  if (kind === "script" && ref === beacon) return;
  if (/^(?:[a-z][\w+.-]*:|[/\\])/i.test(ref)) {
    throw new Error(`${file}: external URL not allowed: ${ref}`);
  }
  const [target, fragment] = ref.split("#");
  const relative = target.split("?")[0];
  const local = relative ? path.resolve(root, path.dirname(file), decodeURIComponent(relative)) : path.join(root, file);
  if (!local.startsWith(root + path.sep) || !statSync(local, { throwIfNoEntry: false })?.isFile()) {
    throw new Error(`${file}: missing file ${ref}`);
  }
  if (fragment && !readFileSync(local, "utf8").includes(`id="${fragment}"`)) {
    throw new Error(`${file}: missing fragment ${ref}`);
  }
}

function checkCss(root, file, css) {
  // image-set() also accepts quoted paths without url().
  for (const [, candidates] of css.matchAll(/image-set\(([^;}]+)/gi)) {
    for (const [, ref] of candidates.matchAll(/(?:^|,)\s*["']([^"']+)["']/g)) {
      checkRef(root, file, ref);
    }
  }
  for (const [, ref] of css.matchAll(/(?:url\(\s*|@import\s*(?=["']))["']?([^"')]+)["']?/gi)) {
    checkRef(root, file, ref.trim());
  }
}

// The page and its SVGs use ordinary static tags. Check URL attributes even on
// assets the browser would skip for the current screen size or colour scheme.
function checkMarkup(root, file, text) {
  for (const [, css] of text.matchAll(/<style\b[^>]*>([\s\S]*?)<\/style>/gi)) {
    checkCss(root, file, css);
  }
  for (const [, name, attrs] of text.matchAll(/<([\w-]+)\b([^>]*)>/g)) {
    const tag = name.toLowerCase();
    const attributes = /\s([\w:-]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/g;
    for (const [, key, double, single, bare] of attrs.matchAll(attributes)) {
      const value = (double ?? single ?? bare).trim();
      if (tag === "meta" && /^http-equiv$/i.test(key) && /^refresh$/i.test(value)) {
        throw new Error(`${file}: refresh redirects can navigate to external URLs and are not allowed`);
      }
      if (/^(?:srcset|imagesrcset)$/i.test(key)) {
        for (const candidate of value.split(",")) checkRef(root, file, candidate.trim().split(/\s/)[0]);
      } else if (/^(?:href|src|poster|action|formaction|data|xlink:href)$/i.test(key) ||
          (tag === "meta" && /^content$/i.test(key) && /(?:og|twitter):image["']/i.test(attrs))) {
        checkRef(root, file, value, tag);
      } else if (/^style$/i.test(key)) {
        checkCss(root, file, value);
      }
    }
  }
}

function checkAssets(root) {
  for (const file of readdirSync(root, { recursive: true })) {
    if (/\.(?:ttf|otf|woff2?|eot)$/i.test(file)) {
      const licence = path.join(root, path.dirname(file), "OFL.txt");
      const stat = statSync(licence, { throwIfNoEntry: false });
      if (!stat?.isFile() || !stat.size) throw new Error(`${file}: missing or empty OFL.txt`);
    }
    const read = () => readFileSync(path.join(root, file), "utf8");
    if (file.endsWith(".css")) checkCss(root, file, read());
    if (file.endsWith(".svg")) checkMarkup(root, file, read());
    if (file.endsWith(".webmanifest")) {
      JSON.parse(read(), (key, value) => {
        if (["src", "start_url", "url", "scope"].includes(key)) checkRef(root, file, value);
        return value;
      });
    }
  }
}

function activeMarkup(source) {
  const [first, ...comments] = source.split("<!--");
  const parts = [first];
  for (const comment of comments) {
    const end = comment.indexOf("-->");
    if (end === -1) throw new Error("index.html: unterminated or nested HTML comment");
    parts.push(comment.slice(end + 3));
  }
  // A comment boundary must never turn two fragments into a tag or stamp marker.
  return parts.join("\n");
}

function check(root) {
  const html = activeMarkup(readFileSync(path.join(root, "index.html"), "utf8"));
  // Pin the policy before any resource can be fetched, including during disk preview.
  const head = html.match(/<head>\s*(?:<meta charset="utf-8">\s*)?(<meta [^>]*>)/i);
  if (head?.[1] !== `<meta http-equiv="Content-Security-Policy" content="${policy}">`) {
    throw new Error("index.html: missing or changed CSP");
  }
  checkPlaceholders(html);
  checkMarkup(root, "index.html", html);
  checkAssets(root);
}

function checkPlaceholders(html) {
  for (const [name, marker] of Object.entries(placeholders)) {
    if (html.split(marker).length !== 2) {
      throw new Error(`index.html: ${name} placeholder must appear exactly once`);
    }
  }
}

function stamp(tag, sums, output, root) {
  if (!/^v\d+\.\d+\.\d+$/.test(tag)) throw new Error("Expected release tag vX.Y.Z");
  const zip = `speed-of-light-${tag}-windows-x64.zip`;
  const rows = readFileSync(sums, "utf8").split(/\r?\n/)
    .map(line => line.trim()).filter(line => line.endsWith("-windows-x64.zip"));
  const match = rows[0]?.match(/^([a-f0-9]{64})[ \t]+\*?(.+)$/i);
  if (rows.length !== 1 || match?.[2] !== zip) {
    throw new Error("Expected exactly one SHA-256 checksum for " + zip);
  }
  const hash = match[1].toLowerCase();
  const url = `https://github.com/jwh3times/speed-of-light/releases/download/${tag}/${zip}`;
  const html = readFileSync(path.join(root, "index.html"), "utf8");
  // A literal replacement must select the same occurrence the browser sees.
  checkPlaceholders(activeMarkup(html));
  checkPlaceholders(html);
  writeFileSync(output, html.replace(placeholders.version, tag)
    .replace(placeholders.zip, url).replace(placeholders.sha256, hash));
}

try {
  const [command, ...args] = process.argv.slice(2);
  const site = path.join(import.meta.dirname, "../site");
  if (command === "check" && args.length <= 1) check(path.resolve(args[0] ?? site));
  else if (command === "stamp" && (args.length === 3 || args.length === 4)) {
    stamp(args[0], args[1], args[2], args[3] ?? site);
  } else throw new Error("Usage: site.mjs check [directory] | stamp TAG CHECKSUMS OUTPUT [directory]");
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
