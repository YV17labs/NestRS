import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { fragmentForwarder, fragmentOnEveryRedirect, withFragmentForwarder } from './fragments.mjs';

// The page Astro writes for a redirect (astro/dist/core/routing/3xx.js, `redirectTemplate`).
const page = (to) => `<!doctype html>
<title>Redirecting to: ${to}</title>
<meta http-equiv="refresh" content="0;url=${to}">
<meta name="robots" content="noindex">
<link rel="canonical" href="https://nestrs.dev${to}">
<body>
	<a href="${to}">Redirecting from <code>/old/</code> to <code>${to}</code></a>
</body>`;

function sentBy(to, hash) {
  const body = /^<script>(.*)<\/script>$/s.exec(fragmentForwarder(to))[1];
  const sent = [];
  new Function('location', body)({ hash, replace: (url) => sent.push(url) });
  return sent;
}

test('a request holding a fragment is sent to the destination with it, and one holding none is left to the refresh', () => {
  assert.deepEqual(sentBy('/a/', '#public'), ['/a/#public']);
  assert.deepEqual(sentBy('/main/a/', '#x'), ['/main/a/#x']);
  assert.deepEqual(sentBy('/a/', ''), []);
});

test('a destination closes no element of the page', () => {
  assert.equal(fragmentForwarder('/a/</script><script>alert(1)//').match(/<\/script>/g).length, 1);
  assert.deepEqual(sentBy('/a/</script>', '#x'), ['/a/</script>#x']);
});

test("the forwarder stands ahead of the page's closing body tag, or at the end of a page with none", () => {
  assert.equal(withFragmentForwarder(page('/a/'), '/a/'), page('/a/').replace('</body>', `${fragmentForwarder('/a/')}</body>`));
  assert.equal(withFragmentForwarder('<title>x</title>', '/a/'), '<title>x</title>' + fragmentForwarder('/a/'));
});

test('every redirect page a build wrote carries its forwarder, and the build stops on a redirect with no page', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-fragments-'));
  try {
    for (const folder of ['old', '7.x/old', 'new']) mkdirSync(join(dir, folder), { recursive: true });
    writeFileSync(join(dir, 'old', 'index.html'), page('/new/'));
    writeFileSync(join(dir, '7.x', 'old', 'index.html'), page('/new/'));
    writeFileSync(join(dir, 'new', 'index.html'), '<p>page</p>');
    const done = (redirects) => () => fragmentOnEveryRedirect(redirects).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    done({ '/old/': '/new/', '/7.x/old/': '/new/' })();
    for (const file of [join(dir, 'old', 'index.html'), join(dir, '7.x', 'old', 'index.html')]) {
      assert.equal(readFileSync(file, 'utf8'), withFragmentForwarder(page('/new/'), '/new/'));
    }
    assert.equal(readFileSync(join(dir, 'new', 'index.html'), 'utf8'), '<p>page</p>');
    assert.throws(done({ '/gone/': '/new/' }), (error) => {
      assert.ok(error.message.startsWith('the redirect from `/gone/` has no page at `gone/index.html`'), error.message);
      return true;
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
