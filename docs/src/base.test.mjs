import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { linksUnderBase, paginationUnder, redirectsUnder, rehypeBase, straysOf, withBase } from './base.mjs';
import { bannerOf } from './lines.mjs';

test('a root-absolute href goes under the base', () => {
  assert.equal(withBase('/', '/x/'), '/x/');
  assert.equal(withBase('/main/', '/x/'), '/main/x/');
  assert.equal(withBase('/main', '/x/'), '/main/x/');
  assert.equal(withBase('/main/', '/'), '/main/');
  assert.equal(withBase('/main/', '/x/#h'), '/main/x/#h');
});

test('any other href is left as written', () => {
  for (const href of ['https://a.b/', '//cdn.x/y', '#h', 'x/', 'mailto:a@b', undefined]) {
    assert.equal(withBase('/main/', href), href);
  }
  const expression = { type: 'mdxJsxAttributeValueExpression' };
  assert.equal(withBase('/main/', expression), expression);
});

test('a redirect destination goes under the base, an external one stays', () => {
  assert.deepEqual(redirectsUnder('/main/', { '/a/': '/b/', '/c/': 'https://x.y/' }), {
    '/a/': '/main/b/',
    '/c/': 'https://x.y/',
  });
});

const tree = () => ({
  type: 'root',
  children: [
    {
      type: 'element',
      tagName: 'p',
      properties: {},
      children: [{ type: 'element', tagName: 'a', properties: { href: '/x/' }, children: [] }],
    },
    {
      type: 'mdxJsxFlowElement',
      name: 'LinkCard',
      attributes: [{ type: 'mdxJsxAttribute', name: 'href', value: '/y/' }],
      children: [
        {
          type: 'mdxJsxTextElement',
          name: 'a',
          attributes: [{ type: 'mdxJsxAttribute', name: 'href', value: '/z/' }],
          children: [],
        },
      ],
    },
    { type: 'element', tagName: 'a', properties: { href: '#top' }, children: [] },
  ],
});

const file = () => ({
  data: {
    astro: { frontmatter: { hero: { actions: [{ link: '/' }, { link: 'https://crates.io/' }] } } },
  },
});

test('rehypeBase puts every internal link of a page under the base', () => {
  const t = tree();
  const f = file();
  rehypeBase('/main/')(t, f);
  assert.equal(t.children[0].children[0].properties.href, '/main/x/');
  assert.equal(t.children[1].attributes[0].value, '/main/y/');
  assert.equal(t.children[1].children[0].attributes[0].value, '/main/z/');
  assert.equal(t.children[2].properties.href, '#top');
  const [home, crates] = f.data.astro.frontmatter.hero.actions;
  assert.equal(home.link, '/main/');
  assert.equal(crates.link, 'https://crates.io/');
});

test('rehypeBase under / changes nothing, and needs no file', () => {
  const t = tree();
  const f = file();
  rehypeBase('/')(t, f);
  assert.deepEqual(t, tree());
  assert.deepEqual(f, file());
  assert.doesNotThrow(() => rehypeBase('/main/')(tree(), undefined));
});

const rawUnder = (base, value) => {
  const t = { type: 'root', children: [{ type: 'raw', value }] };
  rehypeBase(base)(t, undefined);
  return t.children[0].value;
};

test('rehypeBase puts the href of an HTML element a .md page writes under the base', () => {
  assert.equal(rawUnder('/main/', '<a href="/getting-started/">Start</a>'), '<a href="/main/getting-started/">Start</a>');
  assert.equal(rawUnder('/main/', "<a class=\"c\" HREF='/x/#h'>"), "<a class=\"c\" HREF='/main/x/#h'>");
  for (const html of ['<a href="https://a.b/">', '<a href="//cdn.x/y">', '<a href="#h">', '<a href="x/">', '<img src="x.png">']) {
    assert.equal(rawUnder('/main/', html), html);
  }
  assert.equal(rawUnder('/', '<a href="/x/">'), '<a href="/x/">');
});

const SAMPLE = '<pre><code>&lt;a href="/posts"&gt;</code></pre>';

test("rehypeBase leaves what a .md page's HTML holds as text", () => {
  for (const html of [
    SAMPLE,
    '<!-- <a href="/x/"> -->',
    `<script>const a = '<a href="/x/">';</script>`,
    '<style>a[href="/x/"] { color: red }</style>',
    '<textarea><a href="/x/"></textarea>',
    '<title>a <a href="/x/"></title>',
    `<a title='say href="/x/"'>`,
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
  }
  assert.equal(rawUnder('/main/', `${SAMPLE}<a href="/x/">`), `${SAMPLE}<a href="/main/x/">`);
  assert.equal(rawUnder('/main/', '<a href=/x/>'), '<a href=/main/x/>');
  assert.equal(rawUnder('/main/', '<title-bar href="/x/">'), '<title-bar href="/main/x/">');
  const page = `<!-- c --><SCRIPT SRC='a.js'>if (a < b) x = "<a href='/x/'>";</SCRIPT>\n<a\n  download href = "/x/"  >`;
  assert.equal(rawUnder('/', page), page);
});

test('the check reads a tag as the rewrite does', () => {
  for (const html of ['<!-- <a href="/x/"> -->', '<textarea><a href="/x/"></textarea>', `<a title='say href="/x/"' href="/main/y/">`]) {
    assert.deepEqual(straysOf('/main/', html), [], html);
  }
  assert.deepEqual(straysOf('/main/', "<a href='/x/'><img src=/y.png>"), ['href="/x/"', 'src="/y.png"']);
});

const withFrontmatter = (frontmatter) => ({ data: { astro: { frontmatter } } });

test('rehypeBase puts a frontmatter prev and next link under the base', () => {
  const f = withFrontmatter({ prev: { link: '/a/' }, next: { link: 'https://x.y/', label: 'Out' } });
  rehypeBase('/main/')(tree(), f);
  assert.equal(f.data.astro.frontmatter.prev.link, '/main/a/');
  assert.deepEqual(f.data.astro.frontmatter.next, { link: 'https://x.y/', label: 'Out' });
  for (const frontmatter of [{ prev: false, next: 'Label' }, { next: { label: 'x' } }]) {
    const g = withFrontmatter(structuredClone(frontmatter));
    rehypeBase('/main/')(tree(), g);
    assert.deepEqual(g, withFrontmatter(frontmatter));
  }
});

test('a frontmatter prev or next link is rendered under the base', () => {
  const pagination = () => ({ prev: { href: '/a/', label: 'A' }, next: { href: '/c/', label: 'C' } });
  const both = pagination();
  paginationUnder('/main/', both, { prev: { link: '/a/' }, next: { link: '/c/' } });
  assert.equal(both.prev.href, '/main/a/');
  assert.equal(both.next.href, '/main/c/');
  const derived = { prev: undefined, next: { href: '/main/b/', label: 'B' } };
  paginationUnder('/main/', derived, { next: 'Custom' });
  assert.equal(derived.next.href, '/main/b/');
  assert.doesNotThrow(() => paginationUnder('/main/', { prev: undefined, next: undefined }, { next: { link: '/c/' } }));
  const root = pagination();
  paginationUnder('/', root, { prev: { link: '/a/' }, next: { link: '/c/' } });
  assert.deepEqual(root, pagination());
});

test('a link out of the base is a stray', () => {
  assert.deepEqual(straysOf('/main/', '<a href="/main/x/">a</a><a class="c" href="/x/#h">b</a>'), ['href="/x/#h"']);
  assert.deepEqual(
    straysOf(
      '/main/',
      '<img src="/x.png"><script type="module" src="/main/_astro/a.js"></script><script src="/_astro/b.js"></script>',
    ),
    ['src="/x.png"', 'src="/_astro/b.js"'],
  );
  assert.deepEqual(straysOf('/main/', '<a title="a > b" href="/x/">'), ['href="/x/"']);
  for (const html of [
    '<a href="https://a.b/">',
    '<a href="//cdn.x/y">',
    '<a href="#h">',
    '<a href="x/">',
    '<link rel="canonical" href="https://nestrs.dev/x/">',
    '<code>&lt;a href="/posts"&gt;</code>',
    `<script>const a = '<a href="/x/">';</script>`,
    '<style>a{background:url("/x.png")}</style>',
    '<option value="/7.x/a/">',
  ]) {
    assert.deepEqual(straysOf('/main/', html), [], html);
  }
  assert.deepEqual(straysOf('/', '<a href="/x/">'), []);
});

test('the banner link is the one opening', () => {
  assert.deepEqual(straysOf('/main/', bannerOf({ line: 'main', latest: '7.x', names: ['7.x', 'main'] }, 'a', () => true)), []);
  assert.deepEqual(straysOf('/main/', '<a rel="noopener" href="/a/">'), ['href="/a/"']);
});

test('a build stops on a stray link, naming its file', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
  try {
    mkdirSync(join(dir, 'a'));
    mkdirSync(join(dir, 'pagefind'));
    writeFileSync(join(dir, 'a', 'index.html'), '<a href="/x/">');
    writeFileSync(join(dir, 'pagefind', 'p.html'), '<a href="/y/">');
    const done = () => linksUnderBase('/main/').hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    assert.throws(done, (error) => {
      assert.match(error.message, /a\/index\.html: href="\/x\/"/);
      assert.doesNotMatch(error.message, /pagefind/);
      return true;
    });
    writeFileSync(join(dir, 'a', 'index.html'), '<a href="/main/x/">');
    assert.doesNotThrow(done);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
