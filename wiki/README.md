# DEOS Wiki

The Wiki is an optional monorepo domain: it takes reviewed knowledge under [`layers/`](layers/index.md) and produces one static bilingual mdBook site. The [publication and embedding contract](../docs/deos/wiki-publication.contract.en.md) owns the integration boundary. The Wiki is not a prerequisite for the framework source package, and no Wiki command requires agent Skills.

## Read and contribute

- [Read the public DEOS Wiki](https://atmo-network.github.io/deos/).
- [English knowledge base](layers/deos/index.en.md) and [Русская база знаний](layers/deos/index.ru.md).
- [`layers/_meta/planes.json`](layers/_meta/planes.json) declares the planes. `layers/deos/` is the strict OKF v0.2 DEOS base plane. Downstream forks add their own plane beside it instead of copying or overriding the base plane.
- [Site README](site/README.md) explains renderer inputs, reader capabilities and output; [`scripts/`](scripts/) owns domain commands. The repository-wide [contributor protocol](../AGENTS.md) also applies here.

## Maintain the corpus

- Treat the Wiki as a reviewed projection of root and package-owned documentation, not a new specification or implementation diary. Preserve each source's evidence scope and limitations; keep plans and release work outside the published corpus.
- Keep EN/RU mirrors under one canonical page identity with equivalent claims. Use concise summaries, peer links and structured `sources[].resource` provenance pointing to the actual source owner. Keep navigation, locale, alias, graph and provenance manifests consistent, without rendering source-document paths as article links.
- Keep images beside their article, with localized alt text and a text equivalent for substantive figures. Use standalone SVG diagrams or the sibling PNG syntax below. The [routing contract](site/docs/routing.contract.en.md#trust-and-isolation) describes the static authoring boundary.
- A storage directory is a group too: it holds at least three distinct pages, otherwise its pages move one level up (to the plane root, a directory becomes a route segment), reconciling links, manifests and routes in one pass. Reading order lives in `_meta/navigation.json`, not in directories, so a top-level page follows the index wherever the metadata places it.
- A titled navigation group holds at least three distinct pages. When removals or moves leave one or two, drop the group's title (an untitled section) so its pages stand at plane level in the same order, URLs and identities unchanged; the validator and compiler reject smaller titled groups.
- Prefer updates or consolidation over new pages that duplicate existing knowledge. When retiring a page, reconcile localized mirrors, aliases, graph links and navigation reachability. Source storage, plane-qualified identities and public routes are separate contracts.
- Read the [adopted OKF reference](references/okf-reference.md) before changing schema or validation. Use the [native Russian guide](references/native-russian-style.md) for Russian prose; automated checks do not replace independent human review of substantive Russian text.
- After preparation, use `wiki/scripts/validate-wiki-trust.sh` for corpus/schema/trust changes, `wiki/scripts/audit-wiki-consolidation.sh` for structural growth and `wiki/scripts/audit-native-russian.sh` for Russian changes. The optional upstream OKF freshness check belongs to reference adoption, not routine builds.

## Author PNGs and formulas

Use `![Localized description](example-image.png)` for a regular sibling PNG. Use a lowercase filename made of alphanumeric segments separated by single hyphens; do not use directories, URLs, query strings, or raw image HTML. The corpus loader opens a regular file without following a final symlink and validates the PNG bytes, not just the extension: up to 8 MiB encoded, 4096 pixels per side, and 4,194,304 pixels total. It checks chunk CRCs and the bounded decoded raster, rejecting animation, unsupported chunks, and trailing data. Keep the image content under ordinary corpus review; structural checks do not verify what an image depicts.

The [TMCTOL selloff chart source](layers/deos/tmctol-selloff-chart.svg) uses `u` (native amount sold divided by the initial native reserve) on the horizontal axis and `p = (1 + u)⁻²` (post-sale spot price divided by the starting spot price in fee-free XYK) on the vertical axis. SVG coordinates are `x = 62 + 200u` and `y = 237 − 176p` (SVG y increases downward). The curve samples `u = 0` through `2` in steps of `0.05`; markers at `½`, `1`, and `2` show `4/9`, `1/4`, and `1/9`. Labels are paths and need no fonts.

To reproduce the sibling [960 × 640 PNG](layers/deos/tmctol-selloff-chart.png), run from `wiki/layers/deos/` with Inkscape 1.4.4 and ImageMagick 7.1.2-36. This check writes only to a temporary directory; `cmp` should exit zero for the unchanged source and PNG.

```sh
(
  set -eu
  tmp=$(mktemp -d)
  trap 'rm -rf -- "$tmp"' EXIT
  inkscape tmctol-selloff-chart.svg --export-width=960 --export-filename="$tmp/raw.png"
  magick "$tmp/raw.png" -strip -define png:exclude-chunks=all "PNG24:$tmp/tmctol-selloff-chart.png"
  cmp "$tmp/tmctol-selloff-chart.png" tmctol-selloff-chart.png
)
```

Formulas normally render as KaTeX HTML and MathML. To opt in to a PNG for one formula, keep the original TeX and append the marker directly after its closing `$` or `$$`, with no intervening space. Keep a selected display formula and its marker on their own block. These examples use the checked-in assets beside the TMCTOL formulas articles:

```markdown
After selling $\Delta S$<!-- formula-png: formula-inline-82fba3cf2a58921e88cfb0da1ff89cb346c613777f9513ef4ca2997f188708d7.png 38x33 baseline=21 --> native tokens:

$$\mathrm{spot\_price}(S) = P_0 + \frac{m \cdot S}{\mathrm{PRECISION}}$$<!-- formula-png: formula-display-0a50b64d9897ed9d660c88a348099ef85809be1a68a0e75b0774ebc3a836727c.png 306x48 -->
```

The filename is `formula-<mode>-<digest>.png`: the lowercase SHA-256 digest covers the UTF-8 bytes of `mode`, one NUL byte, and the trimmed TeX without delimiters, **not** the PNG bytes. Use the reported `cssWidth` and `cssHeight` for `WxH`; the actual PNG must be exactly twice those dimensions in each axis. Inline selections are at most 192×64 CSS px and require `baseline=<baselineCssPx>` (distance from the top of the image, in CSS px, greater than zero and at most the height; up to six decimal places). Display selections omit the baseline and are limited to 2048 CSS px per side and 1,048,576 CSS pixels total. Changing the mode or TeX beyond surrounding whitespace requires a new selection and asset, or removal of the marker to return to ordinary KaTeX. The validator checks the source-derived name and pixel dimensions, not whether the image faithfully depicts the TeX or the supplied baseline is visually correct.

To generate an asset, save one raw TeX expression (no dollar delimiters, at most 4096 UTF-8 bytes) in `formula.tex`. From the repository root, set `chrome` to the absolute path of a locally installed executable reporting `Chrome/157.0.8103.38` and run the following, with `mode=display` for display math. The output path must not already exist; put the generated PNG beside the article and use the JSON geometry in the marker.

```bash
chrome=/absolute/path/to/chrome
mode=inline
input=formula.tex
digest=$(node --input-type=module -e '
  import { createHash } from "node:crypto";
  import { readFileSync } from "node:fs";
  const [mode, file] = process.argv.slice(1);
  console.log(createHash("sha256").update(mode + "\0" + readFileSync(file, "utf8").trim()).digest("hex"));
' "$mode" "$input")
node wiki/site/scripts/render-formula-png.mjs "$chrome" "$mode" "$input" "formula-$mode-$digest.png"
```

The authoring tool uses the repo's pinned Node version, vendored KaTeX and local font files. It requires Linux `unshare` and permission to create user and network namespaces and run sandboxed Chrome within them. Chrome uses a temporary profile and private DevTools pipe, with no host network and no sandbox override; if isolation or browser startup fails, there is no fallback. Chrome is not required for normal builds or validation.

The generated page uses a decorative image with empty alt text and keeps visually hidden MathML from the authored TeX for assistive technology. Inline images are sized relative to the text and baseline-aligned; display images are centered. On narrow screens the PNG can shrink to the available width with its aspect ratio preserved, without reflowing the formula; ordinary wide KaTeX displays can scroll horizontally. Review legibility on a narrow viewport and check the inline baseline and the navy theme, which inverts formula PNGs.

## Validate and publish

- With prepared dependencies, `wiki/scripts/validate-wiki-trust.sh` runs the corpus and tooling checks, including PNG and formula-marker regressions. The full Wiki profile also checks that rendered PNG references resolve and that article PNG bytes match the validated corpus. To run the optional authoring capture test, set `WIKI_FORMULA_CHROME` to the absolute path of the pinned Chrome executable and run `node --test wiki/site/tests/render-formula-png.test.mjs` from the repository root. Without that variable the Chrome capture is skipped; the input rejection test still runs.
- Run `./scripts/validate-local.sh wiki` from the repository root. It prepares pinned Node/npm and mdBook, validates the corpus, builds `wiki/site/dist/` with structural output checks and verifies the shipped native search data, all on Node without a browser; the check does not publish.
- Set `WIKI_BASE_PATH=/deos/ WIKI_SITE_URL=https://atmo-network.github.io/deos/` to validate the reference Pages deployment shape. `WIKI_BASE_PATH` selects the deployment prefix; `WIKI_SITE_URL` adds absolute canonical and alternate links and a sitemap. Neither changes page identity or source storage.
- For a local reader check, serve the Pages output at `/deos/` on loopback with the generated 404 page. In English and Russian at 1280 × 800 and a touch-sized 390 × 844, open Actors System from the index, follow Actor Wakeup Chain, open direct anchors, check diagrams and switch language on the same article. Search for Staking and a section heading. Check Back and Forward, clear an empty search result and check that narrow navigation stays within the viewport. Test both moved destinations per language and verify retired paths are absent from the sitemap and return a bilingual 404. These steps exercise a local build. They do not publish or verify the deployed Pages site.
- Pull-request CI reports the Wiki profile separately from client and framework validation. The Wiki tooling does not read client implementation files or use client npm packages. Corpus provenance still resolves declared repository inputs, including the client package manifest and documentation. The [Pages workflow](../.github/workflows/wiki-pages.yml) runs the same profile before its authorized `gh-pages` update. `wiki/scripts/publish-pages.sh` is a dry run without `--push`; the reference site already uses Pages from `gh-pages` / root.
