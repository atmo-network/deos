import assert from 'node:assert/strict';
import test from 'node:test';
import { renderFormulaPng } from '../scripts/render-formula-png.mjs';
import { assertStaticPng } from '../src/png.mjs';

const chrome = process.env.WIKI_FORMULA_CHROME;
const source = String.raw`\mathrm{reported\_floor\_ratio} = P_{\mathrm{stress}}(x_{\mathrm{reported}}) / P_{\mathrm{reference}}`;

test('formula renderer rejects invalid controls and TeX before launching Chrome', async () => {
  const invocation = { chrome: '/nonexistent/authoring-chrome', mode: 'inline', source };
  await assert.rejects(renderFormulaPng({ ...invocation, chrome: 'chrome' }), /absolute executable path/);
  await assert.rejects(renderFormulaPng({ ...invocation, mode: 'block' }), /Mode must be/);
  await assert.rejects(renderFormulaPng({ ...invocation, source: ' ' }), /nonempty TeX/);
  await assert.rejects(renderFormulaPng({ ...invocation, source: 'x'.repeat(4097) }), /4096 bytes/);
  await assert.rejects(renderFormulaPng({ ...invocation, source: String.raw`\frac{1` }), /KaTeX parse error/);
});

test('opt-in Chrome capture reproduces valid inline and display PNGs', { skip: !chrome }, async () => {
  for (const mode of ['inline', 'display']) {
    const formula = mode === 'inline' ? source : String.raw`\begin{aligned} x &= \lambda S \\ ${source} \end{aligned}`;
    const args = { chrome, mode, source: formula };
    const first = await renderFormulaPng(args);
    assertStaticPng(first.bytes);
    assert.deepEqual(await renderFormulaPng(args), first);
    assert.equal(first.width, 2 * first.cssWidth);
    assert.equal(first.height, 2 * first.cssHeight);
    assert.equal(first.bytes[25], 6, 'PNG has an alpha channel');
    if (mode === 'inline') assert.ok(first.baselineCssPx > 0 && first.baselineCssPx < first.cssHeight);
    else assert.equal(first.baselineCssPx, null);
  }
});
