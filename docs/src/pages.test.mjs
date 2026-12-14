import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { pageIds } from './pages.mjs';

// A folder no test writes: the two-files refusal alone reads the disk, under a folder of its own.
const NOWHERE = new URL('file:///nestrs-pages/');
const page = (entry, data = {}, base = NOWHERE) => ({ entry, base, data });
const refuses = (ids, read, message) => assert.throws(() => ids(read), { name: 'Error', message });
const outside = (entry) => `docs page \`${entry}\` is not served at its path: name each folder and the file in lowercase ASCII letters, digits and \`-\`, ending \`.md\` or \`.mdx\` — \`main\`'s \`nestrs docs\` names a page by its file's path`;
const slugged = (entry) => `docs page \`${entry}\` sets \`slug\`: a page is served at its file's path, which \`main\`'s \`nestrs docs\` names it by — move the file instead`;
const drafted = (entry) => `docs page \`${entry}\` sets \`draft: true\`: \`main\`'s nestrs CLI ships every page of this folder, and one shell builds every line, so a page here is published — keep an unfinished page on its branch`;
const hidden = (entry) => `docs page \`${entry}\` sets \`sidebar.hidden: true\`: every page stands in the menu, where \`menuIn\` (docs/src/menu.mjs) counts it listed (docs/STYLE.md §H) — remove the key`;
const underALine = (entry, route) => `docs page \`${entry}\` stands under a line's name: \`${route}\` belongs to that line, which the site serves under its name, and \`main\`'s \`nestrs docs\` reads a link there as the line's own page — name its first folder or file otherwise`;
const redirectedAt = (entry, route, from) => `docs page \`${entry}\` is served at \`${route}\`, and \`src/redirects/${from.split('/')[1]}.json\` redirects \`${from}\`, which \`main\`'s \`nestrs docs\` reads as that page: a route is a page or a redirect — remove the entry or move the page`;
const both = (other, entry, route) => `docs pages \`${other}\` and \`${entry}\` are both served at \`${route}\`: keep one — \`main\`'s \`nestrs docs\` names a page by its file's path, and one path names one page`;

test("a page's id is its file's path, an index its folder's", () => {
  const ids = pageIds({ '/old/': '/a/' });
  for (const [entry, id] of [
    ['index.mdx', 'index'],
    ['a.mdx', 'a'],
    ['b/c.md', 'b/c'],
    ['b/index.mdx', 'b'],
    ['b/reindex.mdx', 'b/reindex'],
    ['d/e/index.md', 'd/e'],
    ['mains.mdx', 'mains'],
    ['cli/main.mdx', 'cli/main'],
    ['older.mdx', 'older'],
  ]) {
    assert.equal(ids(page(entry, { title: 'T', draft: false })), id, entry);
  }
});

test('a file outside the page grammar is refused, whatever else it holds', () => {
  for (const entry of ['A.mdx', 'a_b.mdx', 'a b.mdx', 'é.mdx', '7.x/cli.mdx', 'a/.mdx', 'a.txt', 'a.MDX', '/a.mdx', 'a//b.mdx']) {
    refuses(pageIds({}), page(entry), outside(entry));
  }
  refuses(pageIds({}), page('Main/x.mdx', { slug: 'x', draft: true }), outside('Main/x.mdx'));
});

test('a frontmatter slug is refused, ahead of a draft', () => {
  const ids = pageIds({});
  refuses(ids, page('a.mdx', { slug: 'b' }), slugged('a.mdx'));
  refuses(ids, page('a.mdx', { slug: '' }), slugged('a.mdx'));
  refuses(ids, page('main/x.mdx', { slug: 'x', draft: true }), slugged('main/x.mdx'));
});

test("a draft is refused, ahead of the line's name", () => {
  const ids = pageIds({});
  refuses(ids, page('a.mdx', { draft: true }), drafted('a.mdx'));
  refuses(ids, page('main/x.mdx', { draft: true }), drafted('main/x.mdx'));
});

test("a page hidden from the menu is refused, after a draft and ahead of the line's name", () => {
  const ids = pageIds({});
  refuses(ids, page('a.mdx', { sidebar: { hidden: true } }), hidden('a.mdx'));
  refuses(ids, page('main/x.mdx', { sidebar: { hidden: true } }), hidden('main/x.mdx'));
  refuses(ids, page('a.mdx', { draft: true, sidebar: { hidden: true } }), drafted('a.mdx'));
  for (const sidebar of [{ hidden: false }, { order: 2 }, null]) {
    assert.equal(pageIds({})(page('a.mdx', { sidebar })), 'a');
  }
});

test("a page under a line's name is refused, ahead of the redirected route", () => {
  for (const [entry, route] of [
    ['main.mdx', '/main/'],
    ['main/index.mdx', '/main/'],
    ['main/x.mdx', '/main/x/'],
    ['main/x/index.md', '/main/x/'],
  ]) {
    refuses(pageIds({}), page(entry), underALine(entry, route));
  }
  refuses(pageIds({ '/main/x/': '/a/' }), page('main/x.mdx'), underALine('main/x.mdx', '/main/x/'));
});

test('a page at a redirected route is refused, naming the entry', () => {
  const ids = pageIds({ '/old/': '/a/', '/b/c/': '/a/', '/index/': '/a/' });
  refuses(ids, page('old.mdx'), redirectedAt('old.mdx', '/old/', '/old/'));
  refuses(ids, page('old/index.mdx'), redirectedAt('old/index.mdx', '/old/', '/old/'));
  refuses(ids, page('b/c.md'), redirectedAt('b/c.md', '/b/c/', '/b/c/'));
  refuses(ids, page('index.mdx'), redirectedAt('index.mdx', '/', '/index/'));
  assert.equal(ids(page('a.mdx')), 'a');
});

test('two files at one id are refused while the first is on disk, in one build', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-pages-'));
  try {
    const base = pathToFileURL(dir + '/');
    mkdirSync(join(dir, 'a'));
    writeFileSync(join(dir, 'a.mdx'), '');
    writeFileSync(join(dir, 'a/index.mdx'), '');
    const ids = pageIds({});
    assert.equal(ids(page('a.mdx', {}, base)), 'a');
    assert.equal(ids(page('a.mdx', {}, base)), 'a');
    refuses(ids, page('a/index.mdx', {}, base), both('a.mdx', 'a/index.mdx', '/a/'));
    assert.equal(pageIds({})(page('a/index.mdx', {}, base)), 'a');
    rmSync(join(dir, 'a.mdx'));
    assert.equal(ids(page('a/index.mdx', {}, base)), 'a');
    writeFileSync(join(dir, 'a.mdx'), '');
    refuses(ids, page('a.mdx', {}, base), both('a/index.mdx', 'a.mdx', '/a/'));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
