// The app icon's pure parts: which master renders each size, and packing and reading an ICO.
// make-icons.mjs rasterizes the masters with headless Edge and writes what these describe.

// The micro tile joins the S's tips, so it stays legible up to this size. The full tile renders
// every size above it.
const MICRO_MAX = 24;
const MICRO_MASTER = 'sol-icon-micro.svg';
const FULL_MASTER = 'sol-icon.svg';

// The kit's ten ICO frames, smallest first.
const ICO_SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
// Every PNG written: the ICO's frames, plus 180 (Apple touch), 192 and 512 (web manifest).
const PNG_SIZES = [...ICO_SIZES, 180, 192, 512].sort((a, b) => a - b);

// One { size, master } per PNG, smallest first.
export function framePlan() {
  return PNG_SIZES.map((size) => ({ size, master: size <= MICRO_MAX ? MICRO_MASTER : FULL_MASTER }));
}

export function icoSizes() {
  return [...ICO_SIZES];
}

// A PNG's width and height, from its IHDR chunk.
export function pngSize(png) {
  if (png.length < 24 || png.readUInt32BE(0) !== 0x89504e47) throw new Error('not a PNG');
  return [png.readUInt32BE(16), png.readUInt32BE(20)];
}

// An ICO of PNG frames: ICONDIR, then one 16-byte ICONDIRENTRY per frame, then the PNGs in order.
// A 256 px side is written as 0.
export function packIco(frames) {
  const header = Buffer.alloc(6);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(frames.length, 4);
  let offset = 6 + 16 * frames.length;
  const entries = frames.map(({ size, png }) => {
    const side = size >= 256 ? 0 : size;
    const entry = Buffer.alloc(16);
    entry.writeUInt8(side, 0);
    entry.writeUInt8(side, 1);
    entry.writeUInt16LE(1, 4);
    entry.writeUInt16LE(32, 6);
    entry.writeUInt32LE(png.length, 8);
    entry.writeUInt32LE(offset, 12);
    offset += png.length;
    return entry;
  });
  return Buffer.concat([header, ...entries, ...frames.map(({ png }) => png)]);
}

// The { size, png } frames an ICO holds, in directory order. Throws when a frame's PNG is not the
// size its directory entry says.
export function readIco(ico) {
  if (ico.length < 6 || ico.readUInt16LE(0) !== 0 || ico.readUInt16LE(2) !== 1) throw new Error('not an ICO');
  const count = ico.readUInt16LE(4);
  const frames = [];
  for (let i = 0; i < count; i += 1) {
    const at = 6 + 16 * i;
    const size = ico.readUInt8(at) || 256;
    const length = ico.readUInt32LE(at + 8);
    const offset = ico.readUInt32LE(at + 12);
    if (offset + length > ico.length) throw new Error(`entry ${i}: its PNG runs past the end of the file`);
    const png = ico.subarray(offset, offset + length);
    const [width, height] = pngSize(png);
    if (width !== size || height !== size) {
      throw new Error(`entry ${i}: the directory says ${size} px, the PNG is ${width}x${height}`);
    }
    frames.push({ size, png });
  }
  return frames;
}

// Throws unless the ICO holds exactly these { size, png } frames, in this order, byte for byte.
export function checkIco(ico, wanted) {
  const frames = readIco(ico);
  if (frames.length !== wanted.length) throw new Error(`ico: ${frames.length} frames, wanted ${wanted.length}`);
  frames.forEach(({ size, png }, i) => {
    if (size !== wanted[i].size) throw new Error(`ico frame ${i}: ${size} px, wanted ${wanted[i].size} px`);
    if (!png.equals(wanted[i].png)) throw new Error(`ico frame ${i}: not the ${size} px PNG`);
  });
}
