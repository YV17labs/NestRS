import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { permalinkOnEveryRoute, permalinksOf, routesIn, unlinkedOf } from './permalinks.mjs';

const LATEST = { line: '7.x', latest: '7.x', names: ['7.x', 'main'] };
const MAIN = { line: 'main', latest: '7.x', names: ['7.x', 'main'] };
const OLDER = { line: '7.x', latest: '8.x', names: ['7.x', '8.x', 'main'] };

test("a page's route is its file's path, an index its folder's, and a partial and the error page have none", () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-permalinks-'));
  try {
    mkdirSync(join(dir, 'b'));
    for (const file of ['index.mdx', 'a.mdx', '404.md', '_note.md', 'b/index.mdx', 'b/c.md', 'b/reindex.mdx', 'b/_shared.mdx', 'b/note.txt']) {
      writeFileSync(join(dir, file), '');
    }
    assert.deepEqual(routesIn(dir), ['/', '/a/', '/b/', '/b/c/', '/b/reindex/']);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("each route the latest release serves answers under its line's name, a moved one at its destination", () => {
  assert.deepEqual(permalinksOf(LATEST, ['/', '/a/', '/a/b/'], { '/old/': '/a/' }), {
    '/7.x/': '/',
    '/7.x/a/': '/a/',
    '/7.x/a/b/': '/a/b/',
    '/7.x/old/': '/a/',
  });
});

test('no other line has permalinks, nor a build of one tree', () => {
  for (const lines of [MAIN, OLDER, null]) {
    assert.deepEqual(permalinksOf(lines, ['/', '/a/'], { '/old/': '/a/' }), {});
  }
});

test("a route with no file under its line's name has no permalink, in the latest release's build alone", () => {
  const files = ['index.html', 'a/index.html', 'a/b/index.html', '404.html', 'reindex.html', '_astro/a.css', '7.x/index.html', '7.x/a/index.html'];
  assert.deepEqual(unlinkedOf(LATEST, files), ['7.x/a/b/index.html']);
  assert.deepEqual(unlinkedOf(LATEST, [...files, '7.x/a/b/index.html']), []);
  for (const lines of [MAIN, OLDER, null]) {
    assert.deepEqual(unlinkedOf(lines, files), []);
  }
});

test("the latest release's build stops on a route with no permalink, naming the file it did not write", () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-permalinks-'));
  try {
    for (const folder of ['a', '7.x', '7.x/a']) mkdirSync(join(dir, folder));
    for (const file of ['index.html', 'a/index.html', '404.html', '7.x/index.html']) writeFileSync(join(dir, file), '');
    const done = (lines) => () => permalinkOnEveryRoute(lines).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    assert.throws(done(LATEST), (error) => {
      assert.ok(error.message.startsWith('1 route(s) of line `7.x`, the latest release, have no permalink'), error.message);
      assert.ok(error.message.endsWith('\n7.x/a/index.html'), error.message);
      return true;
    });
    assert.doesNotThrow(done(MAIN));
    assert.doesNotThrow(done(null));
    writeFileSync(join(dir, '7.x', 'a', 'index.html'), '');
    assert.doesNotThrow(done(LATEST));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
