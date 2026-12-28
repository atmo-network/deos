// Optional Linux authoring tool; not an input to the Wiki build or its validation.
import { spawn } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { isAbsolute, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { typesetDisplay, typesetInline } from '../src/math.mjs';
import { assertStaticPng } from '../src/png.mjs';

export const chromeProduct = 'Chrome/157.0.8103.38';
const katex = new URL('../theme/katex/', import.meta.url);
const dpr = 2;
const padding = 4;
const viewport = 2048;

async function documentFor(markup, mode) {
  const css = await readFile(new URL('katex.min.css', katex), 'utf8');
  // KaTeX lists WOFF/TTF fallbacks after each WOFF2; Chrome needs only the local WOFF2.
  const parts = css.replace(/,url\(fonts\/KaTeX_[\w-]+\.(?:woff|ttf)\)\s*format\("(?:woff|truetype)"\)/g, '')
    .split(/url\((fonts\/KaTeX_[\w-]+\.woff2)\)/);
  const embedded = await Promise.all(parts.map(async (part, i) => {
    if (i % 2 === 0) return part;
    const data = await readFile(new URL(part, katex));
    return `url(data:font/woff2;base64,${data.toString('base64')})`;
  }));
  const style = embedded.join('');
  if (!style.includes('data:font/woff2;') || /url\((?!data:font\/woff2;)/.test(style)) throw new Error('Unexpected KaTeX stylesheet font URLs');
  return `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; font-src data:">
<style>${style}
body{margin:${padding}px;font:16px sans-serif;color:#111;line-height:normal}
#formula{display:inline-block;white-space:nowrap;vertical-align:top}.katex-display{margin:0}
#baseline{display:inline-block;width:0;height:0}
</style><div id="formula">${markup}${mode === 'inline' ? '<span id="baseline"></span>' : ''}</div>`;
}

// Chrome's private CDP transport uses NUL-delimited JSON over child fds 3/4.
function pipeSession(child) {
  const input = child.stdio[3];
  const output = child.stdio[4];
  let id = 0, pending, message = '', failure, stderr = '';
  const stop = error => {
    failure ??= error;
    pending?.reject(failure);
    pending = undefined;
  };
  child.stderr.setEncoding('utf8').on('data', chunk => { stderr = (stderr + chunk).slice(-4096); });
  child.once('error', stop);
  child.once('close', (code, signal) => stop(new Error(`Chrome pipe closed (${code ?? signal}): ${stderr.trim()}`)));
  input.on('error', stop);
  output.on('error', stop);
  output.setEncoding('utf8').on('data', chunk => {
    message += chunk;
    if (message.length > 12 * 1024 * 1024) return stop(new Error('Chrome pipe response exceeds limit'));
    for (let end; (end = message.indexOf('\0')) !== -1;) {
      const frame = message.slice(0, end);
      message = message.slice(end + 1);
      try {
        const response = JSON.parse(frame);
        if (response.id !== pending?.id || !pending) continue;
        if (response.error) pending.reject(new Error(`${pending.method}: ${response.error.message}`));
        else pending.resolve(response.result);
        pending = undefined;
      } catch (error) { stop(error); }
    }
  });
  const timer = setTimeout(() => stop(new Error('Chrome formula capture timed out')), 30_000);
  return {
    send(method, params = {}, sessionId) {
      if (failure) return Promise.reject(failure);
      return new Promise((resolve, reject) => {
        pending = { id: ++id, method, resolve, reject };
        input.write(`${JSON.stringify({ id, method, params, sessionId })}\0`);
      });
    },
    dispose: () => clearTimeout(timer),
  };
}

// Returns intrinsic pixels, intended CSS dimensions, and (inline only) the distance
// from image top to the surrounding text baseline, in CSS px.
export async function renderFormulaPng({ chrome, source, mode }) {
  if (!chrome || !isAbsolute(chrome)) throw new Error('Select Chrome with an absolute executable path');
  if (mode !== 'inline' && mode !== 'display') throw new Error('Mode must be inline or display');
  if (typeof source !== 'string' || !source.trim() || Buffer.byteLength(source) > 4096) throw new Error('Expected one nonempty TeX expression (at most 4096 bytes)');
  const markup = (mode === 'inline' ? typesetInline : typesetDisplay)(source.trim());
  const html = await documentFor(markup, mode);
  const profile = await mkdtemp(join(tmpdir(), 'deos-formula-'));
  try {
    // The browser (including its background processes) has no host network. No
    // sandbox flags are overridden. A host without user/net namespaces fails closed.
    const child = spawn('unshare', ['--user', '--map-current-user', '--net', '--', chrome,
      '--headless', '--remote-debugging-pipe', `--user-data-dir=${profile}`,
      '--no-first-run', '--disable-background-networking', '--disable-gpu',
      '--disable-lcd-text', '--font-render-hinting=none', '--force-color-profile=srgb', 'about:blank'], {
      detached: true, stdio: ['ignore', 'ignore', 'pipe', 'pipe', 'pipe'],
    });
    const closed = new Promise(resolve => child.once('close', resolve));
    const pipe = pipeSession(child);
    try {
      const { product } = await pipe.send('Browser.getVersion');
      if (product !== chromeProduct) throw new Error(`Expected ${chromeProduct}, got ${product}`);
      const { targetId } = await pipe.send('Target.createTarget', { url: 'about:blank' });
      const { sessionId } = await pipe.send('Target.attachToTarget', { targetId, flatten: true });
      const send = (method, params) => pipe.send(method, params, sessionId);
      await send('Emulation.setDeviceMetricsOverride', { width: viewport, height: viewport, deviceScaleFactor: dpr, mobile: false });
      await send('Emulation.setDefaultBackgroundColorOverride', { color: { r: 0, g: 0, b: 0, a: 0 } });
      const { frameTree: { frame: { id: frameId } } } = await send('Page.getFrameTree');
      await send('Page.setDocumentContent', { frameId, html });
      const measured = await send('Runtime.evaluate', { awaitPromise: true, returnByValue: true, expression: `(async () => {
        await document.fonts.ready;
        const used = [...document.fonts].filter(font => font.status !== 'unloaded');
        if (!used.length || used.some(font => font.status !== 'loaded')) throw Error('KaTeX fonts not loaded');
        const box = document.getElementById('formula').getBoundingClientRect();
        const marker = document.getElementById('baseline')?.getBoundingClientRect();
        return { width: box.right, height: box.bottom, baseline: marker?.top ?? null };
      })()` });
      if (measured.exceptionDetails) throw new Error(measured.exceptionDetails.exception?.description ?? 'Could not measure formula');
      const cssWidth = Math.ceil(measured.result.value.width) + padding;
      const cssHeight = Math.ceil(measured.result.value.height) + padding;
      const baselineCssPx = mode === 'inline' ? measured.result.value.baseline : null;
      if (!(cssWidth > 2 * padding && cssHeight > 2 * padding && cssWidth <= viewport && cssHeight <= viewport && cssWidth * cssHeight * dpr ** 2 <= 4 * 1024 * 1024)) {
        throw new Error('Formula has empty or oversized raster geometry');
      }
      const { data } = await send('Page.captureScreenshot', { format: 'png', fromSurface: true, clip: { x: 0, y: 0, width: cssWidth, height: cssHeight, scale: 1 } });
      const bytes = Buffer.from(data, 'base64');
      assertStaticPng(bytes);
      const width = bytes.readUInt32BE(16), height = bytes.readUInt32BE(20);
      if (width !== cssWidth * dpr || height !== cssHeight * dpr) throw new Error('Unexpected Chrome screenshot dimensions');
      return { bytes, width, height, cssWidth, cssHeight, baselineCssPx };
    } finally {
      pipe.dispose();
      if (child.pid) {
        try { process.kill(-child.pid, 'SIGKILL'); } catch (error) { if (error.code !== 'ESRCH') throw error; }
      }
      await closed;
    }
  } finally {
    await rm(profile, { recursive: true, force: true });
  }
}

const usage = `Usage: node wiki/site/scripts/render-formula-png.mjs /absolute/path/to/chrome inline|display formula.tex new-output.png
Render one raw TeX expression (without dollar delimiters) using local ${chromeProduct}.
Requires Linux user/network namespaces. Reports dimensions and inline baseline as JSON; never overwrites output.`;

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  try {
    const args = process.argv.slice(2);
    if (args.length === 1 && args[0] === '--help') console.log(usage);
    else {
      if (args.length !== 4 || !args[3].endsWith('.png')) throw new Error(usage);
      const [chrome, mode, input, output] = args;
      const { bytes, ...geometry } = await renderFormulaPng({ chrome, mode, source: await readFile(input, 'utf8') });
      await writeFile(output, bytes, { flag: 'wx' });
      console.log(JSON.stringify(geometry));
    }
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
