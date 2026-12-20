import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import test from 'node:test';
import { defaultWikiRoot, loadCorpus, loadImageAssets } from '../src/corpus.mjs';
import { renderMath } from '../src/math.mjs';
import { projectBooks } from '../src/projection.mjs';

const source = String.raw`\Delta S`;
const nameFor = (mode, tex) => `formula-${mode}-${createHash('sha256').update(`${mode}\0${tex}`).digest('hex')}.png`;
const inlineName = nameFor('inline', source);
const selection = (name = inlineName, geometry = '38x33 baseline=21') => `<!-- formula-png: ${name} ${geometry} -->`;
const inline = `$${source}$${selection()}`;
const sibling = join(defaultWikiRoot, 'deos/tmctol-formulas.en.md');

test('formula opt-in binds the trimmed TeX, mode, geometry and a plain sibling', () => {
  assert.deepEqual(renderMath(`$ ${source} $${selection()}`).pngs, [{ name: inlineName, width: 76, height: 66 }]);
  assert.throws(() => renderMath(inline.replace('Delta', 'delta')), /Stale formula PNG/);
  assert.throws(() => renderMath(`$$${source}$$${selection()}`), /Stale formula PNG/);
  assert.throws(() => renderMath(`\`${inline}\``), /orphan formula PNG/);
  assert.throws(() => renderMath(inline.replace('<!--', ' <!--')), /orphan formula PNG/);
  assert.throws(() => renderMath(inline.replace(inlineName, `../${inlineName}`)), /orphan formula PNG/);
  assert.throws(() => renderMath(inline.replace('baseline=21', 'baseline=34')), /Invalid formula PNG geometry/);
  assert.throws(() => loadImageAssets(inline.replace('38x33', '39x33'), sibling), /dimensions differ/);
  assert.throws(() => loadImageAssets(`$x$${selection(nameFor('inline', 'x'))}`, sibling), /ENOENT/);
});

test('both pilot chapters project the same two PNGs with accessible MathML only', () => {
  const corpus = loadCorpus();
  const { files } = projectBooks(corpus, {}, '/deos/');
  for (const locale of ['en', 'ru']) {
    const prefix = `books/${locale}/src/deos/`;
    const chapter = files.get(`${prefix}tmctol-formulas.md`);
    const selections = [...chapter.matchAll(/<span class="wiki-formula-png wiki-formula-png-(inline|display)">(.*?)<img src="([^"]+)" alt=""([^>]*)><\/span>/g)];
    assert.deepEqual(selections.map(match => match[1]), ['display', 'inline']);
    for (const [, mode, accessible, name, geometry] of selections) {
      assert.match(accessible, /<math\b[^>]*><semantics>/);
      assert.match(accessible, /<annotation encoding="application\/x-tex">&#92;/);
      assert.doesNotMatch(accessible, /katex-html|aria-hidden/);
      assert.equal(accessible.includes('display="block"'), mode === 'display');
      if (mode === 'inline') assert.match(geometry, /vertical-align:-0\.75em/);
      assert.ok(files.get(`${prefix}${name}`).equals(files.get(`books/en/src/deos/${name}`)));
    }
    assert.match(chapter, /class="katex-html" aria-hidden="true"/);
    assert.doesNotMatch(chapter, /<!-- formula-png:/);
  }
});
