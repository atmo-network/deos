/*
Domain: Wiki mathematical notation
Owns: Rendering authored $...$ and $$...$$ notation to static markup before the renderer runs.
Excludes: What a formula claims, subtle typography review, browser-side typesetting and network access.
*/
import { createHash } from 'node:crypto';
import katex from '../theme/katex/katex.mjs';

// A build, not a viewer, decides. A malformed formula fails the build instead of shipping red text to
// a reader, so the artifact never contains maths the project has not seen typeset.
const inline = { displayMode: false, throwOnError: true, output: 'htmlAndMathml', strict: false };
const display = { displayMode: true, throwOnError: true, output: 'htmlAndMathml', strict: false };

const escapeHtml = value => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');

// Fenced blocks, inline code and escaped dollars are literal text, so they are copied through
// untouched. Everything else is scanned for the two delimiters the corpus documents.
const literal = /(^|\n)(```[\s\S]*?\n```|~~~[\s\S]*?\n~~~)|(`+)([\s\S]*?)\3|\\\$/g;

function splitLiterals(markdown) {
  const parts = [];
  let last = 0;
  for (const match of markdown.matchAll(literal)) {
    if (match.index > last) parts.push({ math: true, text: markdown.slice(last, match.index) });
    parts.push({ math: false, text: match[0] });
    last = match.index + match[0].length;
  }
  if (last < markdown.length) parts.push({ math: true, text: markdown.slice(last) });
  return parts;
}

export const formulaPngMarker = '<!-- formula-png:';
const pngSelection = /^<!-- formula-png: (formula-(?:inline|display)-[a-f0-9]{64}\.png) ([1-9]\d{0,3})x([1-9]\d{0,3})(?: baseline=(\d{1,2}(?:\.\d{1,6})?))? -->/;

// mdBook parses Markdown between inline HTML tags. Encode text after the KaTeX
// safety check, leaving tags, attributes and existing HTML entities untouched.
function mapMarkupText(markup, encode) {
  return markup.split(/(<(?:[^>"']|"[^"]*"|'[^']*')*>)/).map((token, i) => i % 2 ? token : encode(token)).join('');
}

const numericEntity = char => `&#${char.codePointAt(0)};`;

function protectMarkdownText(text) {
  return text.replace(/[\\*_`~\[\]|]/g, numericEntity);
}

function renderPngFormula(selection, source, mode, options, stats) {
  const [, name, width, height, baseline] = selection;
  const digest = createHash('sha256').update(`${mode}\0${source}`).digest('hex');
  if (name !== `formula-${mode}-${digest}.png`) throw new Error(`Stale formula PNG for ${mode} TeX: ${name}`);
  const w = Number(width), h = Number(height), b = Number(baseline);
  if (!source || Buffer.byteLength(source) > 4096 || w > 2048 || h > 2048 || w * h > 1024 * 1024 ||
      (mode === 'inline' ? w > 192 || h > 64 || !(b > 0 && b <= h) : baseline !== undefined)) {
    throw new Error(`Invalid formula PNG geometry or source: ${name}`);
  }
  stats.pngs.push({ name, width: w * 2, height: h * 2 });
  const markup = assertTypesetMarkup(katex.renderToString(source, { ...options, output: 'mathml' }));
  const mathml = mapMarkupText(markup, text =>
    text.replace(/&(?:#[xX][\da-fA-F]+|#\d+|[A-Za-z][A-Za-z0-9]*);|[^a-zA-Z0-9 ]/gu,
      char => char.length > 1 && char.startsWith('&') ? char : numericEntity(char)));
  const sizing = mode === 'inline' ? ` style="width:${w / 16}em;vertical-align:${(b - h) / 16}em"` : '';
  return `<span class="wiki-formula-png wiki-formula-png-${mode}">${mathml}<img src="${name}" alt="" width="${w}" height="${h}"${sizing}></span>`;
}

// `$$...$$` may run across lines; `$...$` stays on one line, otherwise ordinary prose containing two
// dollar signs would swallow a paragraph.
function typeset(text, stats) {
  const out = [];
  let index = 0;
  while (index < text.length) {
    const open = text.indexOf('$$', index);
    const single = text.indexOf('$', index);
    if (open === -1 && single === -1) break;
    const displayMode = open !== -1 && open === single;
    const start = displayMode ? open : single;
    if (start > index) out.push(text.slice(index, start));
    const close = displayMode ? text.indexOf('$$', start + 2) : nextInlineClose(text, start + 1);
    if (close === -1) {
      out.push(text.slice(start));
      index = text.length;
      break;
    }
    const source = text.slice(start + (displayMode ? 2 : 1), close).trim();
    const mode = displayMode ? 'display' : 'inline';
    const options = displayMode ? display : inline;
    stats[mode]++;
    index = close + (displayMode ? 2 : 1);
    const selection = text.startsWith(formulaPngMarker, index) && pngSelection.exec(text.slice(index));
    if (selection) {
      if (displayMode && (text.slice(text.lastIndexOf('\n', start - 1) + 1, start).trim() || !/^[ \t]*(?:\r?\n|$)/.test(text.slice(index + selection[0].length)))) {
        throw new Error('Display formula PNG selection must be on its own block');
      }
      out.push(renderPngFormula(selection, source, mode, options, stats));
      index += selection[0].length;
    } else {
      const markup = assertTypesetMarkup(katex.renderToString(source, options), `${mode} math`);
      out.push(mapMarkupText(markup, protectMarkdownText));
    }
  }
  out.push(text.slice(index));
  return out.join('');
}

function nextInlineClose(text, from) {
  for (let index = from; index < text.length; index++) {
    if (text[index] === '\\') { index++; continue; }
    if (text[index] === '\n') return -1;
    if (text[index] === '$') return index;
  }
  return -1;
}

// Returns the markdown with typeset markup in place of the notation, plus the counts that tell a book
// whether it needs the stylesheet at all.
export function renderMath(markdown) {
  const source = String(markdown);
  const stats = { inline: 0, display: 0, pngs: [] };
  const markers = source.split(formulaPngMarker).length - 1;
  const parts = splitLiterals(source).map(part => (part.math ? typeset(part.text, stats) : part.text));
  if (markers !== stats.pngs.length) throw new Error('Invalid or orphan formula PNG selection');
  return { markdown: parts.join(''), ...stats, hasMath: stats.inline + stats.display > 0 };
}

// KaTeX markup must stay inert: no script, no event handler, no remote reference and no colour of its
// own, so the formula inherits the page text colour on both themes instead of painting a background.
export function assertTypesetMarkup(markup, where = 'math') {
  if (/<script|on[a-z]+\s*=|javascript:|<iframe|<img/i.test(markup)) throw new Error(`${where}: typeset markup must stay inert`);
  if (/background(-color)?\s*:/i.test(markup)) throw new Error(`${where}: typeset markup must not paint a background`);
  if (/\ssrc\s*=/.test(markup)) throw new Error(`${where}: typeset markup must not reference remote assets`);
  return markup;
}

// Small helper for documentation and tests that need one formula without a whole page.
export function typesetInline(source) {
  return assertTypesetMarkup(katex.renderToString(source, inline));
}

export function typesetDisplay(source) {
  return assertTypesetMarkup(katex.renderToString(source, display));
}

export const escapeFormulaText = escapeHtml;
