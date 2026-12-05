import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { faultsOf, lineOnEveryPage } from './faults.mjs';
import { bannerOf } from './lines.mjs';

const MAIN = { line: 'main', latest: '7.x', names: ['7.x', 'main'] };
const LATEST = { line: '7.x', latest: '7.x', names: ['7.x', 'main'] };
const SELECT = '<nestrs-line-select><label><select><option value="/" selected>7.x</option></select></label></nestrs-line-select>';
const GROUP = '<div class="sl-hidden md:sl-flex print:hidden right-group">';
const page = ({ title = SELECT, group = '', sidebar = '', banner = '' }) =>
  `<html><body><header><div class="title-wrapper sl-flex"><a href="/main/"></a>${title}</div>${GROUP}${group}</div></header>${sidebar}<main>${banner}</main></body></html>`;

test('a page carries its line: the select once, ahead of the group a phone hides, and the banner off the latest release', () => {
  const banner = bannerOf(MAIN, 'a', () => true);
  assert.deepEqual(faultsOf(MAIN, page({ banner })), []);
  assert.deepEqual(faultsOf(LATEST, page({})), []);
  assert.deepEqual(faultsOf(MAIN, page({ sidebar: '<span id="b"data-line="main"></span>' })), []);
  assert.deepEqual(faultsOf(MAIN, page({ banner, sidebar: `<div class="mobile-preferences">${SELECT}</div>` })), [
    'the version select renders 2 times, not once',
  ]);
  assert.deepEqual(faultsOf(MAIN, page({ banner, title: '' })), ['the version select renders 0 times, not once']);
  assert.deepEqual(faultsOf(MAIN, page({ banner, title: '', group: SELECT })), [
    'the version select renders after the start of `right-group`, the header group Starlight hides below 50rem',
  ]);
  assert.deepEqual(faultsOf(MAIN, page({ banner }).replace('right-group', 'end-group')), [
    'no `right-group`, the header group Starlight hides below 50rem: the select is placed against it',
  ]);
  assert.deepEqual(faultsOf(MAIN, page({})), ['the line banner renders for [], not for [main]']);
  assert.deepEqual(faultsOf(MAIN, page({ banner: banner + banner })), ['the line banner renders for [main, main], not for [main]']);
  assert.deepEqual(faultsOf(LATEST, page({ banner })), ['the line banner renders for [main], not for []']);
});

test('what a page holds as text is no select, and a redirect carries no line', () => {
  const banner = bannerOf(MAIN, 'a', () => true);
  const text = `<pre><code>&lt;nestrs-line-select&gt;</code></pre><!-- ${SELECT} --><script>const s = '${SELECT}';</script><xmp>${SELECT}</xmp><iframe>${SELECT}</iframe><nestrs-line-select-help>`;
  assert.deepEqual(faultsOf(MAIN, page({ banner, sidebar: text })), []);
  assert.deepEqual(faultsOf(MAIN, '<!doctype html><title>Redirecting to: /main/b/</title><meta http-equiv="refresh" content="0;url=/main/b/"><body><a href="/main/b/">b</a></body>'), []);
});

test('a versioned build stops on a page that does not carry its line, naming its file', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-lines-'));
  try {
    const banner = bannerOf(MAIN, 'a', () => true);
    for (const folder of ['a', 'b', 'pagefind']) mkdirSync(join(dir, folder));
    writeFileSync(join(dir, 'index.html'), page({ banner }));
    writeFileSync(join(dir, 'a', 'index.html'), page({ banner, sidebar: SELECT }));
    writeFileSync(join(dir, 'b', 'index.html'), page({}));
    writeFileSync(join(dir, 'pagefind', 'p.html'), '<p>');
    const done = (lines) => () => lineOnEveryPage(lines).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    assert.throws(done(MAIN), {
      message: [
        '2 fault(s) in how the pages of line `main` carry it (docs/src/faults.mjs, `faultsOf`):',
        'a/index.html: the version select renders 2 times, not once',
        'b/index.html: the line banner renders for [], not for [main]',
      ].join('\n'),
    });
    assert.doesNotThrow(done(null));
    writeFileSync(join(dir, 'a', 'index.html'), page({ banner }));
    writeFileSync(join(dir, 'b', 'index.html'), page({ banner }));
    assert.doesNotThrow(done(MAIN));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
