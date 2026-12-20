/*
Domain: Wiki MathML renderer integration
Owns: Preservation of KaTeX MathML and surrounding prose across the pinned mdBook Markdown parser.
Excludes: Browser DOM recovery, assistive technology output and formula typography.
*/
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { mdbook } from '../scripts/toolchain.mjs';
import { renderMath } from '../src/math.mjs';
import katex from '../theme/katex/katex.mjs';

const renderer = process.env.MDBOOK ?? fileURLToPath(new URL('../target/bin/mdbook', import.meta.url));
const inline = String.raw`P_{\mathrm{xyk\_ref}}`;
const aligned = String.raw`\begin{aligned}
P_{\mathrm{xyk\_ref}} &= A \\
P_{\mathrm{net\_ref}} &= B
\end{aligned}`;
const trailing = ', in foreign tokens per native token.';
const formulas = [{ source: inline, displayMode: false }, { source: aligned, displayMode: true }];
const math = html => [...html.matchAll(/<math\b[^>]*>[\s\S]*?<\/math>/g)].map(match => match[0]);
// Compare the text after one HTML decoding pass for the fixture's Markdown punctuation.
const punctuation = html => html.replace(/&#(\d+|x[0-9a-f]+);/gi, (entity, value) => {
  const code = /^x/i.test(value) ? Number.parseInt(value.slice(1), 16) : Number(value);
  return [42, 92, 95].includes(code) ? String.fromCharCode(code) : entity;
});

test('pinned mdBook preserves KaTeX MathML, exact TeX annotations and inline trailing prose', async t => {
  assert.equal(execFileSync(renderer, ['--version'], { encoding: 'utf8' }).trim(), `mdbook v${mdbook.version}`);
  const root = mkdtempSync(join(tmpdir(), 'deos-math-markdown-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  mkdirSync(join(root, 'src'));
  writeFileSync(join(root, 'book.toml'), '[book]\ntitle = "MathML regression"\n');
  writeFileSync(join(root, 'src', 'SUMMARY.md'), '# Summary\n\n- [MathML](math.md)\n');
  const { markdown } = renderMath(`The reference is $${inline}$${trailing}\n\n$$\n${aligned}\n$$\n`);
  writeFileSync(join(root, 'src', 'math.md'), markdown);
  execFileSync(renderer, ['build', root], { stdio: 'pipe' });
  const page = readFileSync(join(root, 'book', 'math.html'), 'utf8');
  const rendered = math(page).map(punctuation);

  await t.test('both TeX annotations survive byte-for-byte', () => {
    const annotations = rendered.map(tree => tree.match(/<annotation encoding="application\/x-tex">([\s\S]*?)<\/annotation>/)?.[1].replaceAll('&amp;', '&'));
    assert.deepEqual(annotations, [inline, aligned]);
  });
  await t.test('both MathML subtrees match direct KaTeX output', () => {
    const expected = formulas.flatMap(({ source, displayMode }) => math(katex.renderToString(source, { displayMode, output: 'mathml', strict: false })));
    assert.deepEqual(rendered, expected);
  });
  await t.test('inline trailing prose remains outside the formula and in the same paragraph', () => {
    const paragraph = page.match(/<p>The reference is [\s\S]*?<\/p>/)?.[0];
    assert.ok(paragraph?.endsWith(`</span>${trailing}</p>`), 'trailing prose must follow the closed inline KaTeX wrapper');
    assert.ok(!rendered.some(tree => tree.includes(trailing)), 'MathML must not absorb trailing prose');
  });
});
