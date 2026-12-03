import { test } from 'node:test';
import assert from 'node:assert/strict';
import { paginationUnder, redirectsUnder, rehypeBase, withBase } from './base.mjs';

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
