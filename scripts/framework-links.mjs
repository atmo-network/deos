// Reject packaged Markdown that points at a path the framework payload excludes.
//
// The payload is assembled from an allowlist in `package-framework.sh`, so a relative
// link that works in the checkout can dangle in the archive. This check reads the
// staged tree before the tar is written.
//
// Ignored on purpose:
//   - external URLs, anchors, mailto and asset references. Links to this repository's
//     main branch must use the selected local copy when the payload includes it;
//   - Iverson brackets such as `[t>0]` followed by a parenthesised expression, which
//     look like links but are mathematics;
//   - upstream package sources under `template/vendor/<package>/`, whose own prose is
//     third-party content and not part of the DEOS documentation contract.
import fs from 'node:fs';
import path from 'node:path';
import assert from 'node:assert/strict';

const LINK = /\[([^\]]{0,200}?)\]\(([^)\s]+)\)/g;
const IGNORED_SCHEME = /^(?:https?:|mailto:|asset:|#)/;
const MOVING_REPO_TARGET = /^https:\/\/github\.com\/atmo-network\/deos\/(?:blob|tree)\/main\/([^?#]+)/;
// Our own notes live directly under `template/vendor/` or one package directory deep.
const OUR_VENDOR_NOTE = /^template\/vendor\/(?:README\.md|[^/]+\/(?:DEOS-BACKPORT|DEOS-CORRECTION|SECURITY-BACKPORT)\.md)$/;
// Iverson brackets pair a comparison label with an arithmetic neighbour such as
// [t>0](48+2t-1); a relative path like 05-not-shipped.sh is a real link.
const IVERSON_LABEL = /[<>=]/;
const IVERSON_TARGET = /^\d[^./\\]*$/;

function isIverson(label, target) {
  return IVERSON_LABEL.test(label) && IVERSON_TARGET.test(target);
}

function isOurDocument(rel) {
  if (!rel.endsWith('.md')) return false;
  if (!rel.startsWith('template/vendor/')) return true;
  return OUR_VENDOR_NOTE.test(rel);
}

function decode(target) {
  try {
    return decodeURIComponent(target.split('#')[0]);
  } catch {
    return target.split('#')[0];
  }
}

export function scan(root) {
  const broken = [];
  const walk = (rel) => {
    const absolute = path.join(root, rel);
    const stat = fs.lstatSync(absolute);
    if (stat.isDirectory()) {
      for (const name of fs.readdirSync(absolute).sort()) {
        walk(rel ? `${rel}/${name}` : name);
      }
      return;
    }
    if (!stat.isFile() || !isOurDocument(rel)) return;
    const text = fs.readFileSync(absolute, 'utf8');
    for (const match of text.matchAll(LINK)) {
      const [, label, raw] = match;
      const moving = MOVING_REPO_TARGET.exec(raw);
      if (!moving && IGNORED_SCHEME.test(raw)) continue;
      const target = decode(moving ? moving[1] : raw);
      if (!target || isIverson(label, target)) continue;
      const resolved = path.resolve(moving ? root : path.dirname(absolute), target);
      const inside = path.relative(root, resolved);
      if (inside.startsWith('..') || path.isAbsolute(inside)) {
        broken.push({ file: rel, target: raw, reason: 'outside payload' });
        continue;
      }
      if (moving) {
        if (fs.existsSync(resolved)) {
          broken.push({ file: rel, target: raw, reason: 'use the packaged target instead of main' });
        }
      } else if (!fs.existsSync(resolved)) {
        broken.push({ file: rel, target: raw, reason: 'missing target' });
      }
    }
  };
  walk('');
  return broken;
}

function selfTest(work) {
  const root = path.join(work, 'fixture');
  fs.mkdirSync(path.join(root, 'docs'), { recursive: true });
  fs.mkdirSync(path.join(root, 'shipped'), { recursive: true });
  fs.writeFileSync(path.join(root, 'shipped', 'target.md'), '# target\n');
  const good = '# Good\n\n[target](../shipped/target.md) [anchor](#x) [url](https://example.org/a.md)\n' +
    'Iverson: `[t>0]` with (48 + 2t - 1) stays prose; `[t>0](48+2t-1)` stays math.\n';
  fs.writeFileSync(path.join(root, 'docs', 'good.md'), good);
  assert.deepEqual(scan(root), [], 'a valid payload has no findings');

  const repo = 'https://github.com/atmo-network/deos/blob/';
  const moving = `${repo}main/shipped/target.md#target`;
  fs.writeFileSync(path.join(root, 'docs', 'navigation.md'),
    `[selected](${moving}) [full repository](${repo}main/BACKLOG.md) [history](${repo}v0.7.30/shipped/target.md)\n`);
  assert.deepEqual(scan(root), [
    { file: 'docs/navigation.md', target: moving, reason: 'use the packaged target instead of main' },
  ]);
  fs.rmSync(path.join(root, 'docs', 'navigation.md'));

  fs.writeFileSync(path.join(root, 'docs', 'bad.md'), '# Bad\n\n[excluded](../../README.md)\n');
  const findings = scan(root);
  assert.equal(findings.length, 1, 'one broken link is reported');
  assert.equal(findings[0].file, 'docs/bad.md');
  fs.rmSync(path.join(root, 'docs', 'bad.md'));

  fs.writeFileSync(path.join(root, 'docs', 'bad.md'), '# Bad\n\n[missing](./absent.md)\n');
  const missing = scan(root);
  assert.equal(missing.length, 1, 'a missing target is reported');
  assert.equal(missing[0].reason, 'missing target');
  fs.rmSync(path.join(root, 'docs', 'bad.md'));

  fs.mkdirSync(path.join(root, 'template', 'vendor', 'pkg'), { recursive: true });
  fs.writeFileSync(path.join(root, 'template', 'vendor', 'pkg', 'README.md'), '[third-party](absent.md)\n');
  fs.writeFileSync(path.join(root, 'template', 'vendor', 'README.md'), '[ours](../../shipped/target.md)\n');
  assert.deepEqual(scan(root), [], 'upstream vendor prose is not our contract');

  fs.writeFileSync(path.join(root, 'template', 'vendor', 'pkg', 'DEOS-CORRECTION.md'),
    '[missing relative](absent.md)\n');
  const correction = scan(root);
  assert.equal(correction.length, 1, 'a missing target in our vendor correction note is reported');
  assert.equal(correction[0].file, 'template/vendor/pkg/DEOS-CORRECTION.md');
  assert.equal(correction[0].reason, 'missing target');
  fs.rmSync(path.join(root, 'template', 'vendor', 'pkg', 'DEOS-CORRECTION.md'));

  fs.writeFileSync(path.join(root, 'docs', 'bad.md'), '# Bad\n\n[stage](05-not-shipped.sh)\n');
  const numbered = scan(root);
  assert.equal(numbered.length, 1, 'a missing numbered script is reported');
  assert.equal(numbered[0].target, '05-not-shipped.sh');
  assert.equal(numbered[0].reason, 'missing target');
  fs.rmSync(path.join(root, 'docs', 'bad.md'));

  fs.writeFileSync(path.join(root, 'template', 'vendor', 'README.md'), '[ours](../../absent.md)\n');
  assert.equal(scan(root).length, 1, 'our own vendor note is still checked');
  console.log('framework links: selected sources, full checkout, missing and vendor-prose cases pass');
}

const [action, root] = process.argv.slice(2);
if (action === '--self-test') {
  const work = fs.mkdtempSync(path.join(process.env.TMPDIR || '/tmp', 'deos-links-'));
  try {
    selfTest(work);
  } finally {
    fs.rmSync(work, { recursive: true, force: true });
  }
} else if (action === '--root' && root) {
  const findings = scan(root);
  if (findings.length) {
    for (const finding of findings) {
      console.error(`[ERROR] ${finding.reason}: ${finding.target} in ${finding.file}`);
    }
    process.exitCode = 1;
  } else {
    console.log('framework links: every packaged Markdown link resolves inside the payload');
  }
} else {
  console.error('Usage: framework-links.mjs --root DIR | --self-test');
  process.exitCode = 2;
}
