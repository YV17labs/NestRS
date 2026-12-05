import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { permalinksOf, routesIn } from './permalinks.mjs';

const LATEST = { line: '7.x', latest: '7.x', names: ['7.x', 'main'] };
const MAIN = { line: 'main', latest: '7.x', names: ['7.x', 'main'] };
const OLDER = { line: '7.x', latest: '8.x', names: ['7.x', '8.x', 'main'] };

test("a page's route is its file's path, an index its folder's, and the error page has none", () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-permalinks-'));
  try {
    mkdirSync(join(dir, 'b'));
    for (const file of ['index.mdx', 'a.mdx', '404.md', 'b/index.mdx', 'b/c.md', 'b/reindex.mdx', 'b/note.txt']) {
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
