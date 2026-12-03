import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { baseOf, branchOf, builtPages, hrefIn, kindOf, readLines } from './lines.mjs';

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
