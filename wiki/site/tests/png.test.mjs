import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, symlinkSync, truncateSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { crc32, deflateSync } from 'node:zlib';
import { loadCorpus, loadImageAssets } from '../src/corpus.mjs';
import { projectBooks } from '../src/projection.mjs';
import { assertStaticPng } from '../src/png.mjs';

const signature = Buffer.from('89504e470d0a1a0a', 'hex');
function chunk(type, data = Buffer.alloc(0)) {
  const bytes = Buffer.alloc(data.length + 12);
  bytes.writeUInt32BE(data.length);
  bytes.write(type, 4);
  data.copy(bytes, 8);
  bytes.writeUInt32BE(crc32(bytes.subarray(4, -4)), bytes.length - 4);
  return bytes;
}
function header({ width = 1, height = 1, depth = 8, color = 6, interlace = 0 } = {}) {
  const data = Buffer.alloc(13);
  data.writeUInt32BE(width);
  data.writeUInt32BE(height, 4);
  data.set([depth, color, 0, 0, interlace], 8);
  return chunk('IHDR', data);
}
const pixels = deflateSync(Buffer.from([0, 1, 2, 3, 255]));
const idat = data => chunk('IDAT', data);
const end = chunk('IEND');
const png = (...chunks) => Buffer.concat([signature, ...chunks]);
const image = png(header(), idat(pixels), end);

test('validates static PNG scanlines, split IDAT, Adam7 and filtered indexed color', () => {
  assert.doesNotThrow(() => assertStaticPng(image));
  assert.doesNotThrow(() => assertStaticPng(png(header({ interlace: 1 }), idat(pixels.subarray(0, 5)), idat(pixels.subarray(5)), end)));
  const indexed = header({ width: 2, color: 3 });
  const palette = chunk('PLTE', Buffer.alloc(6));
  assert.doesNotThrow(() => assertStaticPng(png(indexed, palette, idat(deflateSync(Buffer.from([1, 1, 0]))), end)));
  assert.throws(() => assertStaticPng(png(indexed, palette, idat(deflateSync(Buffer.from([1, 1, 1]))), end)), /palette index/);
});

test('rejects invalid PNG containers, dimensions, animation and nondecodable pixels', () => {
  const badCrc = Buffer.from(image);
  badCrc[badCrc.length - 1] ^= 1;
  for (const [invalid, reason] of [
    [Buffer.from('not PNG'), /signature/],
    [badCrc, /CRC/],
    [image.subarray(0, -1), /truncated/],
    [image.subarray(0, -end.length), /missing PNG IEND/],
    [Buffer.concat([image, Buffer.of(0)]), /trailing bytes/],
    [png(header({ width: 0 }), idat(pixels), end), /dimensions/],
    [png(header({ width: 4097 }), idat(pixels), end), /dimensions/],
    [png(header({ width: 4096, height: 4096 }), idat(pixels), end), /dimensions/],
    [png(header({ depth: 4 }), idat(pixels), end), /image format/],
    [png(header(), chunk('acTL', Buffer.alloc(8)), idat(pixels), end), /animated/],
    [png(header(), idat(pixels.subarray(0, -1)), end), /deflate/],
    [png(header(), idat(Buffer.concat([pixels, Buffer.of(0)])), end), /trailing deflate/],
    [png(header(), idat(deflateSync(Buffer.alloc(4))), end), /incorrect PNG raster/],
    [png(header(), idat(deflateSync(Buffer.alloc(6))), end), /oversized/],
    [png(header(), idat(deflateSync(Buffer.of(5, 0, 0, 0, 0))), end), /row filter/],
    [png(header(), idat(pixels), chunk('pHYs', Buffer.alloc(9)), idat(pixels), end), /invalid PNG pHYs/],
  ]) assert.throws(() => assertStaticPng(invalid), reason);
});

test('only loads referenced regular siblings as exact Buffers in both locales', t => {
  const root = mkdtempSync(join(tmpdir(), 'deos-wiki-png-'));
  t.after(() => rmSync(root, { force: true, recursive: true }));
  writeFileSync(join(root, 'asset.png'), image);
  writeFileSync(join(root, 'unreferenced.png'), 'not a PNG');
  const svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1">\n  <circle cx="0" cy="0" r="1" fill="#000000"/>\n</svg>\n';
  writeFileSync(join(root, 'diagram.svg'), svg);
  symlinkSync('asset.png', join(root, 'symlink.png'));
  mkdirSync(join(root, 'directory.png'));
  writeFileSync(join(root, 'huge.png'), '');
  truncateSync(join(root, 'huge.png'), 8 * 1024 * 1024 + 1);
  const en = join(root, 'page.en.md');
  const corpus = loadCorpus();
  const plane = corpus.planes.find(plane => plane.id === 'deos');
  for (const [locale, alt, diagram] of [['en', 'Graphic', 'Diagram'], ['ru', 'График', 'Диаграмма']]) {
    const body = `Text ![${alt}](asset.png).\n\n![${alt}](asset.png)\n\n![${diagram}](diagram.svg)\n`;
    const page = plane.pages.get(`${locale}/tmctol-formulas`);
    page.body = body;
    page.images = loadImageAssets(body, join(root, `page.${locale}.md`));
    assert.deepEqual(page.images, new Map([['diagram.svg', svg], ['asset.png', image]]));
  }
  const shared = plane.pages.get('en/index');
  shared.body += '\n\n![Shared graphic](asset.png)\n';
  shared.images = loadImageAssets(shared.body, en);
  const { graph, files } = projectBooks(corpus, {}, '/deos/');
  assert.equal(graph.base_path, '/deos/');
  for (const [locale, alt] of [['en', 'Graphic'], ['ru', 'График']]) {
    const directory = `books/${locale}/src/deos`;
    assert.deepEqual(files.get(`${directory}/asset.png`), image);
    assert.equal(files.get(`${directory}/diagram.svg`), svg);
    assert.ok(!files.has(`${directory}/unreferenced.png`));
    const markdown = files.get(`${directory}/tmctol-formulas.md`);
    assert.ok(markdown.includes(`Text ![${alt}](asset.png).\n\n![${alt}](asset.png)`));
    assert.ok(markdown.includes('](diagram.svg)'));
  }
  writeFileSync(join(root, 'asset.png'), png(header(), idat(deflateSync(Buffer.of(0, 3, 2, 1, 255))), end));
  shared.images = loadImageAssets(shared.body, en);
  assert.throws(() => projectBooks(corpus, {}, '/deos/'), /conflicting image output books\/en\/src\/deos\/asset\.png/);
  assert.throws(() => loadImageAssets('Text ![Diagram](diagram.svg).', en), /plain lowercase sibling/);
  writeFileSync(join(root, 'diagram.svg'), svg.replace('<svg ', '<svg onload="run()" '));
  assert.throws(() => loadImageAssets('![Diagram](diagram.svg)', en), /expected an inert local SVG/);
  for (const dest of ['https://example.invalid/asset.png', '//example.invalid/asset.png', '/asset.png', '../asset.png', './asset.png', 'nested/asset.png', 'nested\\asset.png', '%61sset.png', 'asset.png#x', 'asset.png?x', 'Asset.PNG', 'data:image/png;base64,abc']) {
    assert.throws(() => loadImageAssets(`See ![Image](${dest}).`, en), /plain lowercase sibling/);
  }
  for (const alt of ['', '   ', '&nbsp;', '&#x200b;', '***']) assert.throws(() => loadImageAssets(`![${alt}](asset.png)`, en), /empty PNG alternative/);
  assert.throws(() => loadImageAssets('![Good](asset.png) ![](asset.png)', en), /empty PNG alternative/);
  assert.throws(() => loadImageAssets('![Image][ref]\n\n[ref]: asset.png', en), /expected !/);
  assert.throws(() => loadImageAssets('See <img src="asset.png" alt="Image">', en), /use Markdown/);
  assert.throws(() => loadImageAssets('![Image](missing.png)', en), { code: 'ENOENT' });
  assert.throws(() => loadImageAssets('![Image](symlink.png)', en), { code: 'ELOOP' });
  assert.throws(() => loadImageAssets('![Image](directory.png)', en), /regular sibling/);
  assert.throws(() => loadImageAssets('![Image](huge.png)', en), /encoded size limit/);
});
