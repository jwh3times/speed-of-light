import { test } from 'node:test';
import assert from 'node:assert/strict';
import { checkIco, framePlan, icoSizes, packIco, pngSize, readIco } from './icons.mjs';

// A stand-in PNG: the signature, an IHDR chunk naming its size, and some bytes unique to it.
function fakePng(width, height = width) {
  const png = Buffer.alloc(33 + width);
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(png, 0);
  png.writeUInt32BE(13, 8);
  png.write('IHDR', 12, 'ascii');
  png.writeUInt32BE(width, 16);
  png.writeUInt32BE(height, 20);
  png.fill(width & 0xff, 33);
  return png;
}

test('the micro master renders 16 to 24 px and the full master every size above, smallest first', () => {
  assert.deepEqual(framePlan(), [
    { size: 16, master: 'sol-icon-micro.svg' },
    { size: 20, master: 'sol-icon-micro.svg' },
    { size: 24, master: 'sol-icon-micro.svg' },
    { size: 32, master: 'sol-icon.svg' },
    { size: 40, master: 'sol-icon.svg' },
    { size: 48, master: 'sol-icon.svg' },
    { size: 64, master: 'sol-icon.svg' },
    { size: 96, master: 'sol-icon.svg' },
    { size: 128, master: 'sol-icon.svg' },
    { size: 180, master: 'sol-icon.svg' },
    { size: 192, master: 'sol-icon.svg' },
    { size: 256, master: 'sol-icon.svg' },
    { size: 512, master: 'sol-icon.svg' },
  ]);
});

test('a PNG size comes from its IHDR, and anything else is refused', () => {
  assert.deepEqual(pngSize(fakePng(40, 30)), [40, 30]);
  assert.throws(() => pngSize(Buffer.from('<svg xmlns="http://www.w3.org/2000/svg"/>')), /not a PNG/);
  assert.throws(() => pngSize(fakePng(16).subarray(0, 20)), /not a PNG/);
});

test("the ICO holds the kit's ten frames, smallest first", () => {
  assert.deepEqual(icoSizes(), [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]);
});

test('the plan renders every size the ICO needs', () => {
  const planned = new Set(framePlan().map((frame) => frame.size));
  for (const size of icoSizes()) assert.ok(planned.has(size), `${size} px`);
});

test('an ICO packed from PNGs reads back with the same count, sizes and payloads', () => {
  const sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
  const pngs = sizes.map((size) => fakePng(size));
  const frames = readIco(packIco(sizes.map((size, i) => ({ size, png: pngs[i] }))));
  assert.equal(frames.length, 10);
  assert.deepEqual(frames.map((frame) => frame.size), sizes);
  frames.forEach((frame, i) => assert.ok(frame.png.equals(pngs[i]), `payload of ${sizes[i]} px`));
});

test('the ICO header and directory follow the format', () => {
  const ico = packIco([{ size: 16, png: fakePng(16) }, { size: 256, png: fakePng(256) }]);
  assert.deepEqual([...ico.subarray(0, 6)], [0, 0, 1, 0, 2, 0]);
  // Entry 1: 16 x 16, no palette, one plane, 32 bpp, 49 bytes at offset 6 + 2 * 16 = 38.
  assert.deepEqual([...ico.subarray(6, 22)], [16, 16, 0, 0, 1, 0, 32, 0, 49, 0, 0, 0, 38, 0, 0, 0]);
  // Entry 2: 256 is written as 0, 289 bytes at offset 38 + 49 = 87.
  assert.deepEqual([...ico.subarray(22, 38)], [0, 0, 0, 0, 1, 0, 32, 0, 0x21, 1, 0, 0, 87, 0, 0, 0]);
  assert.equal(ico.length, 87 + 289);
});

test('reading an ICO fails when a frame is not the size its entry says', () => {
  const read = (png) => () => readIco(packIco([{ size: 32, png }]));
  assert.throws(read(fakePng(48)), /entry 0: the directory says 32 px, the PNG is 48x48/);
  assert.throws(read(fakePng(32, 48)), /entry 0: the directory says 32 px, the PNG is 32x48/);
  assert.throws(read(fakePng(48, 32)), /entry 0: the directory says 32 px, the PNG is 48x32/);
});

test('reading refuses a file that is not an ICO', () => {
  const ico = packIco([{ size: 16, png: fakePng(16) }]);
  const cursor = Buffer.from(ico);
  cursor.writeUInt16LE(2, 2);
  assert.throws(() => readIco(cursor), /not an ICO/);
  const reserved = Buffer.from(ico);
  reserved.writeUInt16LE(1, 0);
  assert.throws(() => readIco(reserved), /not an ICO/);
  assert.throws(() => readIco(ico.subarray(0, 4)), /not an ICO/);
});

test('checking an ICO passes the frames it was packed from and names any difference', () => {
  const frames = [16, 32, 256].map((size) => ({ size, png: fakePng(size) }));
  const ico = packIco(frames);
  assert.doesNotThrow(() => checkIco(ico, frames));
  assert.throws(() => checkIco(ico, frames.slice(0, 2)), /3 frames, wanted 2/);
  assert.throws(() => checkIco(packIco([frames[1], frames[0], frames[2]]), frames), /frame 0: 32 px, wanted 16 px/);
  const other = { size: 32, png: Buffer.concat([fakePng(32), Buffer.from([1])]) };
  assert.throws(() => checkIco(ico, [frames[0], other, frames[2]]), /frame 1: not the 32 px PNG/);
});

test('reading refuses a frame that runs past the end of the file', () => {
  const ico = packIco([{ size: 16, png: fakePng(16) }, { size: 32, png: fakePng(32) }]);
  assert.throws(() => readIco(ico.subarray(0, ico.length - 1)), /entry 1: its PNG runs past the end of the file/);
});
