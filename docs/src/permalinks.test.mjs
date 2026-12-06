import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { llmsFilesOf, permalinkOnEveryLlmsFile, permalinkOnEveryRoute, permalinksOf, routesIn, unlinkedOf } from './permalinks.mjs';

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

test("the latest release's llms.txt family is what its build wrote for an agent, and no other build has one", () => {
  const files = ['index.html', 'llms.txt', 'llms-full.txt', 'llms-small.txt', '_llms-txt/guides.txt', 'robots.txt', 'a/llms.txt', '7.x/llms.txt', '7.x/index.html'];
  assert.deepEqual(llmsFilesOf(LATEST, files), ['_llms-txt/guides.txt', 'llms-full.txt', 'llms-small.txt', 'llms.txt']);
  for (const lines of [MAIN, OLDER, null]) {
    assert.deepEqual(llmsFilesOf(lines, files), []);
  }
});

test("the latest release's build writes its llms.txt family under its line's name, the same bytes, and no other build writes any", () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-permalinks-'));
  try {
    mkdirSync(join(dir, '_llms-txt'));
    for (const [file, text] of [['llms.txt', 'index'], ['llms-full.txt', 'full'], ['_llms-txt/guides.txt', 'guides'], ['robots.txt', 'robots']]) {
      writeFileSync(join(dir, file), text);
    }
    const done = (lines) => permalinkOnEveryLlmsFile(lines).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    for (const lines of [MAIN, null]) {
      done(lines);
      assert.equal(existsSync(join(dir, '7.x')), false);
    }
    done(LATEST);
    assert.equal(readFileSync(join(dir, '7.x', 'llms.txt'), 'utf8'), 'index');
    assert.equal(readFileSync(join(dir, '7.x', 'llms-full.txt'), 'utf8'), 'full');
    assert.equal(readFileSync(join(dir, '7.x', '_llms-txt', 'guides.txt'), 'utf8'), 'guides');
    assert.equal(existsSync(join(dir, '7.x', 'robots.txt')), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
