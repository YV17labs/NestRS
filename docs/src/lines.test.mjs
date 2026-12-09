import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  bannerOf,
  baseOf,
  branchOf,
  builtPages,
  canonicalOf,
  canonicalize,
  hrefIn,
  isSiteHome,
  kindOf,
  lineOf,
  underLine,
  optionsOf,
  readLines,
  refOf,
} from './lines.mjs';

test('a build with no DOCS_LINE is a build of one tree alone', () => {
  assert.equal(readLines({}), null);
  assert.equal(readLines({ DOCS_LINES: '7.x main' }), null);
});

test('the lines are read off DOCS_LINES, the highest major the latest', () => {
  assert.deepEqual(readLines({ DOCS_LINE: 'main', DOCS_LINES: '7.x main', ASTRO_BASE: '/main/' }), {
    line: 'main',
    latest: '7.x',
    names: ['7.x', 'main'],
  });
  const ten = readLines({ DOCS_LINE: '10.x', DOCS_LINES: 'main 9.x 10.x 9.x', ASTRO_BASE: '/' });
  assert.equal(ten.latest, '10.x');
  assert.deepEqual(ten.names, ['9.x', '10.x', 'main']);
  assert.deepEqual(readLines({ DOCS_LINE: '7.x', DOCS_LINES: '7.x' }).names, ['7.x']);
});

test('a line the scheme does not hold stops the build', () => {
  for (const name of ['7.0', 'latest', 'v7', '07.x', 'release/7.x']) {
    assert.throws(() => readLines({ DOCS_LINE: 'main', DOCS_LINES: `${name} main`, ASTRO_BASE: '/main/' }));
  }
  assert.throws(() => readLines({ DOCS_LINE: '8.x', DOCS_LINES: '7.x main', ASTRO_BASE: '/8.x/' }));
  assert.throws(() => readLines({ DOCS_LINE: 'main', DOCS_LINES: 'main', ASTRO_BASE: '/main/' }));
  assert.throws(() => readLines({ DOCS_LINE: 'main', DOCS_LINES: '7.x main', ASTRO_BASE: '/' }));
  assert.throws(() => readLines({ DOCS_LINE: '7.x', DOCS_LINES: '7.x main', ASTRO_BASE: '/main/' }));
});

const lines = { line: 'main', latest: '8.x', names: ['7.x', '8.x', 'main'] };

test('each line has a kind, a path and a branch', () => {
  assert.deepEqual(
    ['main', '8.x', '7.x'].map((name) => kindOf(lines, name)),
    ['unreleased', 'latest', 'older'],
  );
  assert.deepEqual(
    ['main', '8.x', '7.x'].map((name) => baseOf(lines, name)),
    ['/main/', '/', '/7.x/'],
  );
  assert.equal(branchOf('main'), 'main');
  assert.equal(branchOf('7.x'), 'release/7.x');
});

test("a build's ref is its line's branch, main for a build of one tree alone", () => {
  assert.equal(refOf(null), 'main');
  assert.equal(refOf({ line: 'main', latest: '7.x', names: ['7.x', 'main'] }), 'main');
  assert.equal(refOf({ line: '7.x', latest: '7.x', names: ['7.x', 'main'] }), 'release/7.x');
});

test("a page or a route under a line's name is told from every other", () => {
  for (const path of ['main', 'main/x', '/main/', '/main/old/', '7.x/cli', '/10.x/']) {
    assert.equal(underLine(path), true, path);
  }
  for (const path of ['index', 'mains', 'cli/main', '/cli/main/', '/', '', '07.x/cli', 'release/7.x']) {
    assert.equal(underLine(path), false, path);
  }
});

test('a branch names its line, and no other branch does', () => {
  for (const name of ['main', '0.x', '7.x', '10.x']) assert.equal(lineOf(branchOf(name)), name);
  for (const branch of ['release/07.x', 'release/7.0', 'release/next.x', 'release/7.x/fix', 'feat/x', '7.x', '']) {
    assert.equal(lineOf(branch), undefined, branch);
  }
});

test('a page in another line is that page, or that line home when it does not serve it', () => {
  assert.equal(hrefIn(lines, '8.x', 'a/b', () => true), '/a/b/');
  assert.equal(hrefIn(lines, '8.x', 'a/b', () => undefined), '/a/b/');
  assert.equal(hrefIn(lines, '8.x', 'a/b', () => false), '/');
  assert.equal(hrefIn(lines, '7.x', '', () => true), '/7.x/');
  assert.equal(hrefIn(lines, 'main', '404', () => true), '/main/');
});

test('which pages a line serves is read off its build', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-lines-'));
  try {
    mkdirSync(join(dir, '7.x', 'a', 'b'), { recursive: true });
    writeFileSync(join(dir, '7.x', 'a', 'b', 'index.html'), '');
    const built = builtPages(dir);
    assert.equal(built('7.x', 'a/b'), true);
    assert.equal(built('7.x', 'a/c'), false);
    assert.equal(built('8.x', 'a/b'), undefined);
    assert.equal(builtPages(undefined)('7.x', 'a/b'), undefined);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

const main = { line: 'main', latest: '7.x', names: ['7.x', 'main'] };
const latest = { ...main, line: '7.x' };
const old = { line: '7.x', latest: '8.x', names: ['7.x', '8.x', 'main'] };
const yes = () => true;
const no = () => false;
const unknown = () => undefined;

test('a page off the latest release says its line, one sentence per kind', () => {
  assert.equal(bannerOf(latest, 'a', yes), undefined);
  assert.equal(
    bannerOf(main, 'a/b', yes),
    '<span data-line="main">This page documents unreleased work on the <code>main</code> branch, which no release holds yet. Read <a rel="latest-version" href="/a/b/">the latest release\'s docs</a>.</span>',
  );
  assert.match(bannerOf(main, 'a/b', no), /<a rel="latest-version" href="\/">/);
  assert.equal(
    bannerOf(old, 'a', unknown),
    '<span data-line="7.x">This page documents NestRS 7.x, an older major. Read <a rel="latest-version" href="/a/">the latest release\'s docs</a>.</span>',
  );
});

test('a page off the latest release names its latest twin canonical', () => {
  assert.equal(canonicalOf(latest, 'a', yes), undefined);
  assert.equal(canonicalOf(main, 'a', yes), '/a/');
  assert.equal(canonicalOf(main, '', yes), '/');
  assert.equal(canonicalOf(main, 'a', no), undefined);
  assert.equal(canonicalOf(main, '404', yes), undefined);
  assert.equal(canonicalOf(old, 'a', unknown), '/a/');
});

test("the site's one home is the latest release's, or a build of one tree's", () => {
  assert.equal(isSiteHome(null, ''), true);
  assert.equal(isSiteHome(latest, ''), true);
  assert.equal(isSiteHome(main, ''), false);
  assert.equal(isSiteHome(old, ''), false);
  assert.equal(isSiteHome(null, 'a'), false);
  assert.equal(isSiteHome(latest, 'a'), false);
});

test('the canonical link and og:url name one URL', () => {
  const others = () => [
    { tag: 'meta', attrs: { property: 'og:title', content: 'A' } },
    { tag: 'link', attrs: { rel: 'sitemap', href: '/main/sitemap-index.xml' } },
    { tag: 'title', content: 'A' },
  ];
  const head = [
    { tag: 'link', attrs: { rel: 'canonical', href: 'https://nestrs.dev/main/a/' } },
    { tag: 'meta', attrs: { property: 'og:url', content: 'https://nestrs.dev/main/a/' } },
    ...others(),
  ];
  canonicalize(head, 'https://nestrs.dev/a/');
  assert.equal(head[0].attrs.href, 'https://nestrs.dev/a/');
  assert.equal(head[1].attrs.content, 'https://nestrs.dev/a/');
  assert.deepEqual(head.slice(2), others());
});

test('the select offers every line, newest first, the current one selected', () => {
  assert.deepEqual(
    optionsOf(old, 'a', (line) => (line === '7.x' ? undefined : true)),
    [
      { label: 'main', value: '/main/a/', selected: false },
      { label: '8.x', value: '/a/', selected: false },
      { label: '7.x', value: '/7.x/a/', selected: true },
    ],
  );
  assert.equal(optionsOf(main, 'a', no)[1].value, '/');
});
