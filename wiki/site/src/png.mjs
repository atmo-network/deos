import { closeSync, constants, fstatSync, openSync, readSync } from 'node:fs';
import { crc32, inflateSync } from 'node:zlib';

const maxEncodedBytes = 8 * 1024 * 1024;
const maxDimension = 4096;
const maxPixels = 4 * 1024 * 1024;
const signature = Buffer.from('89504e470d0a1a0a', 'hex');
const formats = new Map([[0, [1, [1, 2, 4, 8, 16]]], [2, [3, [8, 16]]], [3, [1, [1, 2, 4, 8]]], [4, [2, [8, 16]]], [6, [4, [8, 16]]]]);
const adam7 = [[0, 0, 8, 8], [4, 0, 8, 8], [0, 4, 4, 8], [2, 0, 4, 4], [0, 2, 2, 4], [1, 0, 2, 2], [0, 1, 1, 2]];

export function readStaticPng(file) {
  const fd = openSync(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const stat = fstatSync(fd);
    if (!stat.isFile()) throw new Error(`${file}: expected a regular sibling PNG`);
    if (stat.size > maxEncodedBytes) throw new Error(`${file}: PNG exceeds encoded size limit`);
    const bytes = Buffer.alloc(stat.size);
    let offset = 0;
    while (offset < bytes.length) {
      const count = readSync(fd, bytes, offset, bytes.length - offset, null);
      if (!count) throw new Error(`${file}: truncated PNG file`);
      offset += count;
    }
    if (readSync(fd, Buffer.alloc(1), 0, 1, null)) throw new Error(`${file}: PNG file grew during read`);
    assertStaticPng(bytes, file);
    return bytes;
  } finally {
    closeSync(fd);
  }
}

function paeth(a, b, c) {
  const p = a + b - c;
  const da = Math.abs(p - a), db = Math.abs(p - b), dc = Math.abs(p - c);
  return da <= db && da <= dc ? a : db <= dc ? b : c;
}

function checkRaster(header, compressed, paletteSize, fail) {
  const { width, height, depth, color, channels, interlace } = header;
  const passes = (interlace ? adam7 : [[0, 0, 1, 1]]).map(([x, y, dx, dy]) => {
    const columns = Math.ceil((width - x) / dx), rows = Math.ceil((height - y) / dy);
    return { columns, rows, stride: Math.ceil(columns * channels * depth / 8) };
  }).filter(({ columns, rows }) => columns > 0 && rows > 0);
  const expected = passes.reduce((size, { rows, stride }) => size + rows * (stride + 1), 0);
  let decoded;
  try {
    decoded = inflateSync(compressed, { maxOutputLength: expected, info: true });
  } catch {
    fail('invalid or oversized PNG deflate stream');
  }
  const { buffer, engine } = decoded;
  if (buffer.length !== expected || engine.bytesWritten !== compressed.length) fail('incorrect PNG raster or trailing deflate data');
  let offset = 0;
  for (const { columns, rows, stride } of passes) {
    let previous = Buffer.alloc(stride);
    for (let y = 0; y < rows; y++) {
      const filter = buffer[offset++];
      if (filter > 4) fail('invalid PNG row filter');
      const row = buffer.subarray(offset, offset += stride);
      // Every bit pattern is a valid sample except an index outside the palette.
      if (color !== 3) continue;
      for (let i = 0; i < stride; i++) {
        const a = i ? row[i - 1] : 0, b = previous[i], c = i ? previous[i - 1] : 0;
        row[i] += filter === 0 ? 0 : filter === 1 ? a : filter === 2 ? b : filter === 3 ? (a + b) >> 1 : paeth(a, b, c);
      }
      for (let x = 0; x < columns; x++) {
        const bit = x * depth;
        if (((row[bit >> 3] >> (8 - depth - (bit & 7))) & ((1 << depth) - 1)) >= paletteSize) fail('invalid PNG palette index');
      }
      previous = row;
    }
  }
}

export function assertStaticPng(bytes, file = '<PNG>') {
  const fail = reason => { throw new Error(`${file}: ${reason}`); };
  if (bytes.length > maxEncodedBytes) fail('PNG exceeds encoded size limit');
  if (!bytes.subarray(0, 8).equals(signature)) fail('invalid PNG signature');
  const idat = [], seen = new Set();
  let header, paletteSize = 0, last;
  for (let offset = 8, chunks = 0; offset < bytes.length;) {
    if (++chunks > 4096) fail('PNG exceeds chunk count limit');
    if (bytes.length - offset < 12) fail('truncated PNG chunk');
    const length = bytes.readUInt32BE(offset);
    const end = offset + 8 + length;
    if (end + 4 > bytes.length) fail('truncated PNG chunk data');
    const type = bytes.toString('latin1', offset + 4, offset + 8);
    if (crc32(bytes.subarray(offset + 4, end)) !== bytes.readUInt32BE(end)) fail(`invalid PNG CRC for ${type}`);
    const data = bytes.subarray(offset + 8, end);
    offset = end + 4;
    if (!header && type !== 'IHDR') fail('PNG must start with IHDR');
    if (type !== 'IDAT' && seen.has(type)) fail(`duplicate PNG ${type}`);
    switch (type) {
      case 'IHDR': {
        if (length !== 13) fail('invalid PNG IHDR length');
        const width = data.readUInt32BE(0), height = data.readUInt32BE(4);
        if (!width || !height || width > maxDimension || height > maxDimension || width * height > maxPixels) fail('PNG dimensions exceed limits or are zero');
        const [depth, color, compression, filter, interlace] = data.subarray(8);
        const [channels, depths] = formats.get(color) ?? [];
        if (!depths?.includes(depth) || compression || filter || interlace > 1) fail('invalid PNG image format');
        header = { width, height, depth, color, channels, interlace };
        break;
      }
      case 'PLTE':
        paletteSize = length / 3;
        if (idat.length || seen.has('tRNS') || !length || length % 3 || paletteSize > 256 || [0, 4].includes(header.color) || (header.color === 3 && paletteSize > 2 ** header.depth)) fail('invalid PNG palette');
        break;
      case 'tRNS': {
        const { color, depth } = header;
        const samples = color === 0 ? 1 : color === 2 ? 3 : 0;
        if (idat.length || (color === 3 ? !length || length > paletteSize : !samples || length !== samples * 2)) fail('invalid PNG transparency');
        for (let i = 0; i < samples; i++) if (data.readUInt16BE(i * 2) >= 2 ** depth) fail('invalid PNG transparency sample');
        break;
      }
      case 'IDAT':
        if ((idat.length && last !== 'IDAT') || (header.color === 3 && !paletteSize)) fail('invalid PNG IDAT order');
        idat.push(data);
        break;
      case 'IEND':
        if (length || !idat.length || offset !== bytes.length) fail('invalid PNG IEND or trailing bytes');
        checkRaster(header, Buffer.concat(idat), paletteSize, fail);
        return;
      case 'acTL': case 'fcTL': case 'fdAT':
        fail('animated PNG is not supported');
        break;
      // Only fixed-size metadata is accepted; no auxiliary compressed payloads.
      case 'sRGB': case 'gAMA': case 'cHRM': case 'pHYs': {
        const sizes = { sRGB: 1, gAMA: 4, cHRM: 32, pHYs: 9 };
        if (length !== sizes[type] || idat.length || (type !== 'pHYs' && paletteSize) ||
            (type === 'sRGB' && data[0] > 3) || (type === 'gAMA' && !data.readUInt32BE(0)) || (type === 'pHYs' && data[8] > 1)) fail(`invalid PNG ${type}`);
        break;
      }
      default:
        fail(`unsupported PNG chunk ${type}`);
    }
    seen.add(type);
    last = type;
  }
  fail('missing PNG IEND');
}
