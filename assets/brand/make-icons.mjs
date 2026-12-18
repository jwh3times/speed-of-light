// Regenerates the app icon's PNGs and .ico from its two SVG masters:
//
//   sol-icon-micro.svg   the micro tile (the S's tips joined), for 16, 20 and 24 px
//   sol-icon.svg         the full app tile, for every size above
//
//   node assets/brand/make-icons.mjs
//
// Edit only the masters, then run this. Both come from the brand kit (kit/web/favicon.svg and
// kit/identity/app.svg), which stays as delivered. Windows only: it rasterizes with headless
// Microsoft Edge (override with MSEDGE=<path>) and packs the .ico from PNG frames. No dependencies.
// Which master renders each size, and the ICO's packing and read-back, are in icons.mjs.
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { framePlan, icoSizes, packIco, pngSize, readIco } from './icons.mjs';

const dir = dirname(fileURLToPath(import.meta.url));
const edge = process.env.MSEDGE ?? 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const profile = join(dir, '.edge-profile');

const pngs = new Map();
for (const { size, master } of framePlan()) {
  const out = join(dir, `sol-icon-${size}.png`);
  rmSync(out, { force: true });
  const page = join(dir, `.wrap-${size}.html`);
  writeFileSync(page, `<!doctype html><html><head><style>html,body{margin:0;background:transparent;overflow:hidden}` +
    `img{position:fixed;left:0;top:0;width:${size}px;height:${size}px}</style></head>` +
    `<body><img src="${master}" alt=""></body></html>`);
  execFileSync(edge, [
    '--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run',
    `--user-data-dir=${profile}`, '--force-device-scale-factor=1',
    '--default-background-color=00000000',
    `--window-size=${size},${size}`, `--screenshot=${out}`, pathToFileURL(page).href,
  ], { stdio: 'ignore', timeout: 60000 });
  rmSync(page, { force: true });
  const png = readFileSync(out);
  const [w, h] = pngSize(png);
  if (w !== size || h !== size) throw new Error(`${out}: got ${w}x${h}, wanted ${size}x${size}`);
  pngs.set(size, png);
  console.log(`png ${size}x${size} from ${master}, ${png.length} bytes`);
}
rmSync(profile, { recursive: true, force: true });

const ico = join(dir, 'sol-icon.ico');
writeFileSync(ico, packIco(icoSizes().map((size) => ({ size, png: pngs.get(size) }))));

// Read the written file back: every frame in order, each the PNG rendered for its size.
const back = readIco(readFileSync(ico));
const wanted = icoSizes();
if (back.length !== wanted.length) throw new Error(`ico: ${back.length} frames, wanted ${wanted.length}`);
back.forEach(({ size, png }, i) => {
  if (size !== wanted[i]) throw new Error(`ico frame ${i}: ${size} px, wanted ${wanted[i]} px`);
  if (!png.equals(pngs.get(size))) throw new Error(`ico frame ${i}: not the ${size} px PNG`);
});
console.log(`ico ${back.length} frames (${wanted.join(', ')} px), verified`);
