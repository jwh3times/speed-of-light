// Regenerates the app icon's PNGs and .ico from sol-icon.svg, the master.
//
//   node assets/brand/make-icons.mjs
//
// Edit only sol-icon.svg, then run this. Windows only: it rasterizes with headless Microsoft Edge
// (override with MSEDGE=<path>) and packs the .ico from PNG entries. No dependencies.
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const dir = dirname(fileURLToPath(import.meta.url));
const edge = process.env.MSEDGE ?? 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const profile = join(dir, '.edge-profile');
const pngSizes = [16, 24, 32, 48, 64, 128, 180, 192, 256, 512];
const icoSizes = [16, 24, 32, 48, 64, 256];

function pngSize(buf) {
  if (buf.readUInt32BE(0) !== 0x89504e47) throw new Error('not a PNG');
  return [buf.readUInt32BE(16), buf.readUInt32BE(20)];
}

const pngs = {};
for (const s of pngSizes) {
  const out = join(dir, `sol-icon-${s}.png`);
  rmSync(out, { force: true });
  const page = join(dir, `.wrap-${s}.html`);
  writeFileSync(page, `<!doctype html><html><head><style>html,body{margin:0;background:transparent;overflow:hidden}` +
    `img{position:fixed;left:0;top:0;width:${s}px;height:${s}px}</style></head>` +
    `<body><img src="sol-icon.svg" alt=""></body></html>`);
  execFileSync(edge, [
    '--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run',
    `--user-data-dir=${profile}`, '--force-device-scale-factor=1',
    '--default-background-color=00000000',
    `--window-size=${s},${s}`, `--screenshot=${out}`, pathToFileURL(page).href,
  ], { stdio: 'ignore', timeout: 60000 });
  rmSync(page, { force: true });
  const buf = readFileSync(out);
  const [w, h] = pngSize(buf);
  if (w !== s || h !== s) throw new Error(`${out}: got ${w}x${h}, wanted ${s}x${s}`);
  pngs[s] = buf;
  console.log(`png ${s}x${s} ${buf.length} bytes`);
}
rmSync(profile, { recursive: true, force: true });

// ICO: ICONDIR + ICONDIRENTRY[n] + PNG payloads.
const header = Buffer.alloc(6);
header.writeUInt16LE(0, 0); header.writeUInt16LE(1, 2); header.writeUInt16LE(icoSizes.length, 4);
const entries = [];
let offset = 6 + 16 * icoSizes.length;
for (const s of icoSizes) {
  const e = Buffer.alloc(16);
  e.writeUInt8(s >= 256 ? 0 : s, 0); e.writeUInt8(s >= 256 ? 0 : s, 1);
  e.writeUInt8(0, 2); e.writeUInt8(0, 3);
  e.writeUInt16LE(1, 4); e.writeUInt16LE(32, 6);
  e.writeUInt32LE(pngs[s].length, 8); e.writeUInt32LE(offset, 12);
  offset += pngs[s].length;
  entries.push(e);
}
const ico = Buffer.concat([header, ...entries, ...icoSizes.map((s) => pngs[s])]);
writeFileSync(join(dir, 'sol-icon.ico'), ico);

// Read back and check the directory.
const back = readFileSync(join(dir, 'sol-icon.ico'));
const n = back.readUInt16LE(4);
for (let i = 0; i < n; i++) {
  const b = 6 + 16 * i;
  const w = back.readUInt8(b) || 256, len = back.readUInt32LE(b + 8), off = back.readUInt32LE(b + 12);
  const [pw] = pngSize(back.subarray(off, off + len));
  if (pw !== w) throw new Error(`ico entry ${i}: dir says ${w}, png is ${pw}`);
}
console.log(`ico ${n} entries, ${back.length} bytes, verified`);
