import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createMarkdownProcessor } from '@astrojs/markdown-remark';
import {
  attributeOf,
  elementsOf,
  linksUnderBase,
  moveUrls,
  pagesIn,
  paginationUnder,
  pathUnder,
  redirectsUnder,
  refreshes,
  rehypeBase,
  straysOf,
  urlsOf,
  withBase,
  writtenIn,
} from './base.mjs';
import { bannerOf } from './lines.mjs';

// Every path is a file: for the tests of which URLs are read, not of where they lead.
const ALL = () => true;

test('a root-absolute href goes under the base', () => {
  assert.equal(withBase('/', '/x/'), '/x/');
  assert.equal(withBase('/main/', '/x/'), '/main/x/');
  assert.equal(withBase('/main', '/x/'), '/main/x/');
  assert.equal(withBase('/main/', '/'), '/main/');
  assert.equal(withBase('/main/', '/x/#h'), '/main/x/#h');
  assert.equal(withBase('/main/', '/my page/?a=1&b=2#h '), '/main/my page/?a=1&b=2#h ');
  assert.equal(withBase('/main/', '/\t/a.b/'), '/main/\t/a.b/');
  assert.equal(withBase('/main/', '/\n/a.b/'), '/main/\n/a.b/');
});

test('any other href is left as written, and no other spelling of a root-absolute one is read', () => {
  for (const href of [
    'https://a.b/', '//cdn.x/y', '/\\a.b/', '#h', 'x/', 'mailto:a@b', '',
    ' /x/', '\t/x/', '\n/x/', '\u0001/x/', '\\x\\', '\\/x/', 'https:/x/', 'HTTPS:\\x\\', undefined, null,
  ]) {
    assert.equal(withBase('/main/', href), href, JSON.stringify(href));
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

test('the walk hands each listed URL of a page to its mover, in document order, and keeps what it returns', () => {
  const t = tree();
  const handed = [];
  moveUrls(t, (url) => {
    handed.push(url);
    return `moved:${url}`;
  });
  assert.deepEqual(handed, ['/x/', '/y/', '/z/', '#top']);
  assert.equal(t.children[0].children[0].properties.href, 'moved:/x/');
  assert.equal(t.children[1].attributes[0].value, 'moved:/y/');
  assert.equal(t.children[1].children[0].attributes[0].value, 'moved:/z/');
  assert.equal(t.children[2].properties.href, 'moved:#top');
  const expression = { type: 'mdxJsxAttributeValueExpression', value: 'x' };
  const other = {
    type: 'root',
    children: [
      {
        type: 'mdxJsxFlowElement',
        name: 'X',
        attributes: [
          { type: 'mdxJsxAttribute', name: 'href', value: expression },
          { type: 'mdxJsxAttribute', name: 'link', value: '/l/' },
          { type: 'mdxJsxAttribute', name: 'data-href', value: '/d/' },
        ],
        children: [],
      },
      { type: 'element', tagName: 'a', properties: { title: '/t/' }, children: [] },
    ],
  };
  const seen = [];
  moveUrls(other, (url) => {
    seen.push(url);
    return url;
  });
  assert.deepEqual(seen, [expression]);
  assert.equal(seen[0], expression);
});

test('the URLs of a built element are its listed attributes, named as HTML writes them', () => {
  assert.deepEqual(
    elementsOf('<a href="/x" title="t" data-href="/n"></a><svg><use xlink:href="/i.svg#a"/></svg><img SRC="/p.png">').flatMap(urlsOf),
    [['href', '/x'], ['xlink:href', '/i.svg#a'], ['src', '/p.png']],
  );
});

test('rehypeBase under / changes nothing, and needs no file', () => {
  const t = tree();
  const f = file();
  rehypeBase('/')(t, f);
  assert.deepEqual(t, tree());
  assert.deepEqual(f, file());
  assert.doesNotThrow(() => rehypeBase('/main/')(tree(), undefined));
});

// The attributes the HTML Standard gives exactly one URL, then SVG's `xlink:href`: [HTML's name, hast's property].
const LISTED = [
  ['action', 'action'], ['cite', 'cite'], ['data', 'data'], ['formaction', 'formAction'], ['href', 'href'],
  ['itemid', 'itemId'], ['poster', 'poster'], ['src', 'src'], ['xlink:href', 'xLinkHref'],
];
const jsx = (name, value) => ({ type: 'mdxJsxFlowElement', name: 'X', attributes: [{ type: 'mdxJsxAttribute', name, value }], children: [] });

test('each listed attribute goes under the base whole, on an element and on an MDX element, and is a stray when it is not', () => {
  for (const [name, property] of LISTED) {
    const element = { type: 'element', tagName: 'x', properties: { [property]: '/u v/?a=1&b=2' }, children: [] };
    const t = { type: 'root', children: [element, jsx(name, '/u'), jsx(property, '/u')] };
    rehypeBase('/main/')(t, undefined);
    assert.equal(element.properties[property], '/main/u v/?a=1&b=2', name);
    assert.deepEqual(t.children.slice(1).map((node) => node.attributes[0].value), ['/main/u', '/main/u'], name);
    assert.deepEqual(straysOf('/main/', `<x ${name}="/u">`, ALL), [`${name}="/u"`]);
    assert.deepEqual(straysOf('/main/', `<x ${name}="/main/u">`, ALL), []);
  }
  const react = { type: 'root', children: [jsx('xlinkHref', '/i.svg#a')] };
  rehypeBase('/main/')(react, undefined);
  assert.equal(react.children[0].attributes[0].value, '/main/i.svg#a');
  assert.deepEqual(straysOf('/main/', '<svg><use xlink:href="/i.svg#a"/></svg>', ALL), ['xlink:href="/i.svg#a"']);
  assert.deepEqual(straysOf('/main/', '<x xlinkhref="/u">', ALL), []);
});

test('what the list does not name is read by neither the rewrite nor the check', () => {
  const expression = { type: 'mdxJsxAttributeValueExpression', value: 'hero' };
  const page = () => ({
    type: 'root',
    children: [
      {
        type: 'element',
        tagName: 'x',
        properties: {
          srcSet: '/a.png 1x, /b.png 2x', imageSrcSet: '/a.png 1x', ping: ['/p', '/q'], style: 'background:url(/t.svg)',
          content: '0;url=/x/', httpEquiv: ['refresh'], value: '/7.x/a/', title: '/t', dataHref: '/x/', className: ['/c'], alt: '/t',
          srcDoc: '/x/', background: '/b.png', longDesc: '/d.html', fill: '/p.svg#g',
        },
        children: [],
      },
      { type: 'element', tagName: 'style', properties: {}, children: [{ type: 'text', value: 'a{background:url(/t.svg)}' }] },
      {
        type: 'mdxJsxFlowElement',
        name: 'X',
        attributes: [
          ...[['srcset', '/a.png 1x'], ['imagesrcset', '/a.png 1x'], ['ping', '/p'], ['style', 'background:url(/t.svg)'], ['content', '0;url=/x/'], ['link', '/x/'], ['title', '/t'], ['href', expression], ['src', null], ['srcdoc', '/x/'], ['background', '/b.png'], ['longdesc', '/d.html'], ['fill', '/p.svg#g']].map(
            ([name, value]) => ({ type: 'mdxJsxAttribute', name, value }),
          ),
          { type: 'mdxJsxExpressionAttribute', value: '...props' },
        ],
        children: [],
      },
    ],
  });
  const t = page();
  rehypeBase('/main/')(t, undefined);
  assert.deepEqual(t, page());
  for (const html of [
    '<img srcset="/a.png 1x, /b.png 2x">',
    '<link imagesrcset="/a.png 1x">',
    '<a ping="/p /q">',
    '<div style="background:url(/t.svg)">',
    '<style>a{background:url(/t.svg)} @import "/x.css";</style>',
    '<meta http-equiv="refresh" content="0;url=/a/">',
    '<option value="/7.x/a/">',
    '<a data-href="/x/" constructor="/y/" title="/z/">',
    `<script>const a = '<a href="/x/">';</script>`,
    '<svg><rect fill="url(/p.svg#g)"/></svg>',
    `<iframe srcdoc="<a href='/x/'>"></iframe>`,
    '<body background="/b.png"><img longdesc="/d.html">',
  ]) {
    assert.deepEqual(straysOf('/main/', html, () => false), [], html);
  }
});

test('the HTML a .md page writes, a raw node, is left as written, and the check stops the build on it', () => {
  const html = '<a href="/x/"><img src="/t.svg"></a>';
  const inline = { type: 'raw', value: '<a href="/y/">' };
  const t = { type: 'root', children: [{ type: 'raw', value: html }, { type: 'element', tagName: 'p', properties: {}, children: [inline] }] };
  rehypeBase('/main/')(t, undefined);
  assert.equal(t.children[0].value, html);
  assert.equal(inline.value, '<a href="/y/">');
  assert.deepEqual(straysOf('/main/', html, ALL), ['href="/x/"', 'src="/t.svg"']);
});

// A `.md` page as Astro's Markdown processor builds it under `base`, `rehypeBase` among its plugins as the config lists it.
const processors = new Map();
const pageUnder = async (base, markdown) => {
  if (!processors.has(base)) {
    processors.set(base, createMarkdownProcessor({ syntaxHighlight: false, smartypants: false, rehypePlugins: [[rehypeBase, base]] }));
  }
  return (await (await processors.get(base)).render(markdown)).code;
};

test('a .md page as Astro builds it: its Markdown link and image go under the base, its HTML is left and stops the build', async () => {
  const markdown = '[the guide](/guide/) ![t](/t.svg) <a href="/x/">x</a>\n';
  const [root, main] = [await pageUnder('/', markdown), await pageUnder('/main/', markdown)];
  assert.ok(main.includes('<a href="/main/guide/">the guide</a>'), main);
  assert.ok(main.includes('src="/main/t.svg"'), main);
  assert.ok(main.includes('<a href="/x/">x</a>'), main);
  assert.equal(main.replaceAll('/main/', '/'), root);
  assert.deepEqual(straysOf('/main/', main, ALL), ['href="/x/"']);
  assert.deepEqual(straysOf('/', root, ALL), []);
});

test("a page is read as the HTML Standard's parser reads it: what it holds as text is no URL", () => {
  for (const html of [
    '<xmp><a href="/d/"></xmp>',
    '<iframe src="/main/d/"><a href="/d/">open</a></iframe>',
    '<noembed><a href="/d/"></noembed>',
    '<noframes><a href="/d/"></noframes>',
    '<plaintext><a href="/d/">',
    '<svg><![CDATA[ a > <a href="/d/"> ]]></svg>',
    '<math><![CDATA[ a > <a href="/d/"> ]]></math>',
    '<textarea><a href="/d/"></textarea>',
    '<title><a href="/d/"></title>',
    '<body><title><a href="/d/"></title>',
  ]) {
    assert.deepEqual(straysOf('/main/', html, ALL), [], html);
  }
  assert.deepEqual(straysOf('/main/', '<body><noscript><img src="/d.png"></noscript>', ALL), ['src="/d.png"']);
  assert.deepEqual(straysOf('/main/', '<template><a href="/d/"></a></template>', ALL), ['href="/d/"']);
  assert.deepEqual(straysOf('/main/', '<!--><a href="/d/">-->', ALL), ['href="/d/"']);
  assert.deepEqual(straysOf('/main/', '<!-- a --!><a href="/d/">-->', ALL), ['href="/d/"']);
});

test('an attribute is the one the parser reads, whatever separates it from the one before', () => {
  for (const html of ['<a class="c"href="/x/">', '<a/href="/x/">', "<a class='c'href='/x/'>"]) {
    assert.deepEqual(straysOf('/main/', html, () => false), ['href="/x/"'], html);
  }
  assert.deepEqual(straysOf('/main/', '<a href=/x"y>', () => false), [`href=${JSON.stringify('/x"y')}`]);
  assert.deepEqual(straysOf('/main/', '<a href="/main/x/" href="/gone/">', (path) => path === 'x/'), []);
  assert.deepEqual(straysOf('/main/', '<p><a href="/d/">one<p>two', ALL), ['href="/d/"']);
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
  assert.deepEqual(straysOf('/main/', '<a href="/main/x/">a</a><a class="c" href="/x/#h">b</a>', ALL), ['href="/x/#h"']);
  assert.deepEqual(
    straysOf(
      '/main/',
      '<img src="/x.png"><script type="module" src="/main/_astro/a.js"></script><script src="/_astro/b.js"></script>',
      ALL,
    ),
    ['src="/x.png"', 'src="/_astro/b.js"'],
  );
  assert.deepEqual(straysOf('/main/', '<a title="a > b" href="/x/">', ALL), ['href="/x/"']);
  for (const html of [
    '<a href="https://a.b/">',
    '<a href="//cdn.x/y">',
    '<a href="#h">',
    '<a href="x/">',
    '<link rel="canonical" href="https://nestrs.dev/x/">',
    '<code>&lt;a href="/posts"&gt;</code>',
    `<script>const a = '<a href="/x/">';</script>`,
    '<option value="/7.x/a/">',
  ]) {
    assert.deepEqual(straysOf('/main/', html, ALL), [], html);
  }
  assert.deepEqual(straysOf('/', '<a href="/x/">', ALL), []);
});

test('a URL names the path a browser asks the build for', () => {
  for (const [url, path] of [
    ['/main/', ''],
    ['/main/x/', 'x/'],
    ['/main/x/#h', 'x/'],
    ['/main/t.svg?v=1', 't.svg'],
    ['/main/a%20b.png', 'a b.png'],
    ['/main/a/../b/', 'b/'],
    ['/main/main/t.svg', 'main/t.svg'],
    ['/%6Dain/x/', 'x/'],
    ['/main/caf%C3%A9/', 'café/'],
    ['/main/a%252Fb', 'a%2Fb'],
    ['/main/100%25.png', '100%.png'],
    ['/main/x/?next=%2Fy%5Cz#%2F', 'x/'],
    ['/main/x/?q=%zz', 'x/'],
    ['/main/x/#%zz', 'x/'],
    ['/main/x/?q=100%#50%', 'x/'],
    ['/main/x/?q=%FF#%C3', 'x/'],
    ['/main/%zz/../x/', 'x/'],
    ['/main/a%2Fb/../x/', 'x/'],
    ['/main/a/%2E%2e/b/', 'b/'],
    ['/main/a/%2e/b/', 'a/b/'],
    ['/main/a%2Epng', 'a.png'],
  ]) {
    assert.equal(pathUnder('/main/', url), path, url);
  }
  for (const url of [
    '/x/', '/main', '/mainly/', '/main/../x/', '/main/%zz', '/main/%2e%2E/x/', '/main/..%2Fpackage.json', '/main/a%2Fb', '/main/a%00',
    '/main/x%2F', '/main/x%2f', '/main/a%5Cb', '/main/a%5cb', '/main/..%5Cpackage.json', '/main%2Fx/',
    '/main/100%', '/main/%FF', '/main/%C3', '/main/%zz?q=1', '/main/%zz#h', '/main/x/%zz',
  ]) {
    assert.equal(pathUnder('/main/', url), undefined, url);
  }
  assert.equal(pathUnder('/', '/'), '');
  assert.equal(pathUnder('/', '/x/'), 'x/');
  assert.equal(pathUnder('/', '/x%2F'), undefined);
  assert.equal(pathUnder('/', '/a%5Cb'), undefined);
  assert.equal(pathUnder('/', '/x/?q=%zz'), 'x/');
  assert.equal(pathUnder('/', '/%zz'), undefined);
  assert.equal(pathUnder('/', '/a/%2e%2E/b/'), 'b/');
});

test('a base names a directory, written with its slash or without', () => {
  for (const base of ['/main', '/main/']) {
    assert.equal(pathUnder(base, '/main/x/'), 'x/', base);
    assert.equal(pathUnder(base, '/main/'), '', base);
    for (const url of ['/mainapple-touch-icon.png', '/mainly/', '/main']) {
      assert.equal(pathUnder(base, url), undefined, `${base} ${url}`);
    }
    assert.deepEqual(straysOf(base, '<link rel="icon" href="/mainapple-touch-icon.png">', ALL), ['href="/mainapple-touch-icon.png"'], base);
    assert.equal(withBase(base, '/apple-touch-icon.png'), '/main/apple-touch-icon.png', base);
  }
});

test('a URL that resolves off the site names no path of the build', () => {
  for (const url of ['/\\a.b/main/', '//a.b/main/', '/\t/a.b/main/', 'https://a.b/main/', 'http://nestrs.invalid/main/', '//', '/\\']) {
    assert.equal(pathUnder('/main/', url), undefined, JSON.stringify(url));
  }
  assert.equal(pathUnder('/', '/\\a.b/'), undefined);
});

test('a URL under the base that names no file of the build is a stray', () => {
  const written = (path) => ['', 'x/', 'topology.svg'].includes(path);
  assert.deepEqual(
    straysOf(
      '/main/',
      '<a href="/main/"><a href="/main/x/#h"><img src="/main/topology.svg"><img src="/main/main/topology.svg"><a href="/main/gone/"><a href="/x/">',
      written,
    ),
    ['src="/main/main/topology.svg"', 'href="/main/gone/"', 'href="/x/"'],
  );
  assert.deepEqual(straysOf('/', '<a href="/x/"><a href="/gone/"><a href="https://a.b/gone/">', written), ['href="/gone/"']);
  assert.deepEqual(straysOf('/main/', '<a rel="latest-version" href="/gone/">', written), []);
  assert.deepEqual(straysOf('/main/', '<a href="/main/guide/%2E%2e/x/"><img src="/main/topology%2Esvg">', written), []);
});

test('a URL escaping a /, a \\ or a NUL is a stray whatever the build wrote, and an escape of the query is not read', () => {
  for (const base of ['/main/', '/']) {
    const under = base.slice(0, -1);
    assert.deepEqual(
      straysOf(base, `<a href="${under}/x%2F"><a href="${under}/a%5Cb"><img src="${under}/a%00"><a href="${under}/x/?next=%2Fy"><a href="${under}/a%252Fb">`, ALL),
      [`href="${under}/x%2F"`, `href="${under}/a%5Cb"`, `src="${under}/a%00"`],
      base,
    );
  }
  assert.deepEqual(straysOf('/main/', '<a href="/%6Dain/x/"><a href="/main/x%2F">', (path) => path === 'x/'), ['href="/main/x%2F"']);
});

test('a malformed escape is read in the path alone: one in the query or the fragment is no stray, one in the path is a stray whatever the build wrote', () => {
  for (const base of ['/main/', '/']) {
    const under = base.slice(0, -1);
    assert.deepEqual(
      straysOf(base, `<a href="${under}/x/?q=%zz"><a href="${under}/x/#%zz"><a href="${under}/x/?q=100%#%FF">`, (path) => path === 'x/'),
      [],
      base,
    );
    assert.deepEqual(
      straysOf(base, `<a href="${under}/%zz"><a href="${under}/100%"><img src="${under}/%FF"><a href="${under}/x/?q=%zz">`, ALL),
      [`href="${under}/%zz"`, `href="${under}/100%"`, `src="${under}/%FF"`],
      base,
    );
    assert.deepEqual(straysOf(base, `<img src="${under}/100%.png"><img src="${under}/100%25.png">`, (path) => path === '100%.png'), [`src="${under}/100%.png"`], base);
  }
});

test('the check reads a root-absolute URL as the rewrite does: no other spelling is checked, and one that resolves off the site is a stray', () => {
  for (const html of ['<a href=" /gone/">', '<a href="\\gone\\">', '<a href="https:/gone/">', '<a href="//a.b/">', '<a href="/\\a.b/">', '<a href="gone/">']) {
    for (const base of ['/main/', '/']) assert.deepEqual(straysOf(base, html, () => false), [], html);
  }
  for (const base of ['/main/', '/']) {
    assert.deepEqual(straysOf(base, '<a href="/\t/a.b/">', ALL), ['href="/\\t/a.b/"'], base);
  }
  assert.deepEqual(straysOf('/', '<a href="/my page/"><a href="/my">', (path) => path === 'my page/'), ['href="/my"']);
});

test('the check reads a value as the HTML parser decoded it, character references included', () => {
  assert.deepEqual(straysOf('/', '<a href="&#47;gone/"><a href="&sol;gone/"><a href=&#x2F;gone/>', () => false), ['href="/gone/"', 'href="/gone/"', 'href="/gone/"']);
  assert.deepEqual(straysOf('/', '<a href="/a&amp;b/"><a href="/caf&eacute;/">', (path) => ['a&b/', 'café/'].includes(path)), []);
  assert.deepEqual(straysOf('/main/', '<a href="/&sol;a.b/"><a href="/&bsol;a.b/">', () => false), []);
});

test('a stray is one line of the report, whatever its URL holds', () => {
  assert.deepEqual(straysOf('/main/', `<a href="/a\n/b"><a href='/c"d'>`, () => false), ['href="/a\\n/b"', 'href="/c\\"d"']);
});

test('a build wrote a file, or the index of a directory', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
  try {
    mkdirSync(join(dir, 'x'));
    mkdirSync(join(dir, 'empty'));
    writeFileSync(join(dir, 'index.html'), '');
    writeFileSync(join(dir, 'x', 'index.html'), '');
    writeFileSync(join(dir, 'topology.svg'), '');
    const written = writtenIn(dir);
    for (const path of ['', 'x/', 'x', 'x/index.html', 'topology.svg']) assert.equal(written(path), true, path);
    for (const path of ['gone/', 'gone.svg', 'empty/', 'empty', 'topology.svg/', 'main/topology.svg']) assert.equal(written(path), false, path);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a build wrote nothing outside its root, nothing a NUL or a name too long names, and another filesystem error is raised', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
  try {
    mkdirSync(join(dir, 'dist', 'x'), { recursive: true });
    writeFileSync(join(dir, 'package.json'), '');
    writeFileSync(join(dir, 'dist', 'x', 'index.html'), '');
    const written = writtenIn(join(dir, 'dist'));
    for (const path of ['../package.json', 'x/../../package.json', 'a\0', 'x/\0', `${'a'.repeat(256)}/`]) assert.equal(written(path), false, JSON.stringify(path));
    assert.equal(written('x/'), true);
    symlinkSync('loop', join(dir, 'dist', 'loop'));
    assert.throws(() => written('loop'), { code: 'ELOOP' });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a build stops on a URL naming a file too long for the filesystem as on any other stray, naming its file', () => {
  const long = 'a'.repeat(256);
  for (const base of ['/main/', '/']) {
    const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
    try {
      const under = base.slice(0, -1);
      writeFileSync(join(dir, 'index.html'), `<a href="${under}/${long}/">`);
      assert.throws(() => linksUnderBase(base).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') }), (error) => {
        assert.ok(error.message.startsWith(`1 URL(s) name no file this build serves under \`${base}\`.`), error.message);
        assert.ok(error.message.endsWith(`\nindex.html: href="${under}/${long}/"`), error.message);
        return true;
      });
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  }
});

test('a build stops on a URL escaping a separator or a NUL, naming its file, though the build wrote the decoded path', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
  try {
    mkdirSync(join(dir, 'dist', 'x'), { recursive: true });
    writeFileSync(join(dir, 'package.json'), '');
    writeFileSync(join(dir, 'dist', 'x', 'index.html'), '');
    writeFileSync(join(dir, 'dist', 'index.html'), '<a href="/main/..%2Fpackage.json"><a href="/main/a%00"><a href="/main/x%2F"><a href="/main/x/">');
    assert.throws(() => linksUnderBase('/main/').hooks['astro:build:done']({ dir: pathToFileURL(join(dir, 'dist') + '/') }), (error) => {
      assert.ok(error.message.endsWith('\nindex.html: href="/main/..%2Fpackage.json"\nindex.html: href="/main/a%00"\nindex.html: href="/main/x%2F"'), error.message);
      return true;
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('every page a build wrote is read, but those of the pagefind/ folder', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
  try {
    for (const folder of ['pagefind', 'pagefind-search', '_astro']) mkdirSync(join(dir, folder));
    for (const file of ['index.html', 'pagefinder.html', 'pagefind/p.html', 'pagefind-search/index.html', '_astro/a.css']) {
      writeFileSync(join(dir, file), file);
    }
    assert.deepEqual(pagesIn(dir), [
      ['index.html', 'index.html'],
      ['pagefind-search/index.html', 'pagefind-search/index.html'],
      ['pagefinder.html', 'pagefinder.html'],
    ]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('the elements of a page are read as the HTML parser reads them, without its text', () => {
  const elements = elementsOf(
    '<!-- <a> --><p class="a > b" CLASS="c">x &lt;i&gt;</p><script src=a.js>"<b>"</script><br/><svg><use xlink:href="#a"/></svg>',
  );
  assert.deepEqual(elements.map((element) => element.tagName), ['p', 'script', 'br', 'svg', 'use']);
  assert.equal(attributeOf(elements[0], 'class'), 'a > b');
  assert.equal(attributeOf(elements[1], 'src'), 'a.js');
  assert.equal(attributeOf(elements[2], 'class'), undefined);
  assert.equal(attributeOf(elements[4], 'xlink:href'), '#a');
  assert.equal(elementsOf('<meta http-equiv="refresh" content="0;url=/a/">').some(refreshes), true);
  assert.equal(elementsOf('<meta http-equiv="&#82;EFRESH" content="0;url=/a/">').some(refreshes), true);
  assert.equal(elementsOf('<meta http-equiv="content-language" content="en">').some(refreshes), false);
  assert.equal(elementsOf('<div http-equiv="refresh" content="0;url=/a/">').some(refreshes), false);
});

test('the banner link is the one opening: an element whose rel holds the word latest-version', () => {
  assert.deepEqual(straysOf('/main/', bannerOf({ line: 'main', latest: '7.x', names: ['7.x', 'main'] }, 'a', () => true), ALL), []);
  for (const html of ['<a rel="noopener LATEST-VERSION" href="/gone/">', '<a rel=latest-version href=/gone/>', "<a rel='latest-version' href='/gone/'>"]) {
    assert.deepEqual(straysOf('/main/', html, () => false), [], html);
  }
  for (const html of ['<a rel="noopener" href="/a/">', '<a rel="not-latest-version" href="/a/">', '<a data-rel="latest-version" href="/a/">']) {
    assert.deepEqual(straysOf('/main/', html, ALL), ['href="/a/"'], html);
  }
});

test('a redirect page Astro writes carries its destination in an <a href>, which the check reads', async () => {
  // Astro's own template, a private file: when an upgrade moves or rewrites it, read what a redirect page holds again.
  const { redirectTemplate } = await import(new URL('./core/routing/3xx.js', import.meta.resolve('astro')).href);
  const page = (to) => redirectTemplate({ status: 301, absoluteLocation: new URL(to, 'https://nestrs.dev'), relativeLocation: to, from: '/main/a/' });
  const written = (path) => path === 'b/';
  assert.equal(elementsOf(page('/main/b/')).some(refreshes), true);
  assert.deepEqual(straysOf('/main/', page('/main/b/'), written), []);
  assert.deepEqual(straysOf('/main/', page('/b/'), written), ['href="/b/"']);
  assert.deepEqual(straysOf('/main/', page('/main/gone/'), written), ['href="/main/gone/"']);
});

test('a build stops on a stray link, naming its file', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
  try {
    for (const page of ['a', 'x', 'pagefind']) mkdirSync(join(dir, page));
    writeFileSync(join(dir, 'x', 'index.html'), '');
    writeFileSync(join(dir, 'pagefind', 'p.html'), '<a href="/y/">');
    const done = () => linksUnderBase('/main/').hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    for (const stray of ['href="/x/"', 'href="/main/main/x/"', 'href="/main/gone/"']) {
      writeFileSync(join(dir, 'a', 'index.html'), `<a ${stray}>`);
      assert.throws(done, (error) => {
        assert.ok(error.message.endsWith(`\na/index.html: ${stray}`), error.message);
        assert.doesNotMatch(error.message, /pagefind/);
        return true;
      });
    }
    writeFileSync(join(dir, 'a', 'index.html'), '<a href="/main/x/"><a href="/main/a/#h">');
    assert.doesNotThrow(done);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('a stopped build says how many URLs, under which base, and who puts one there', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-base-'));
  try {
    writeFileSync(join(dir, '100%.png'), '');
    writeFileSync(join(dir, 'index.html'), '<video poster="/p.png"></video><img src="/main/main/t.svg"><a href="/main/x%2F"><img src="/main/100%.png"><img src="/main/100%25.png">');
    assert.throws(() => linksUnderBase('/main/').hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') }), {
      message: [
        '4 URL(s) name no file this build serves under `/main/`. One written under the base is dead, carries the base twice, or holds in its path an escape that names no file. An escaped `/`, `\\` or NUL (`%2F`, `%5C`, `%00`) names none, so a `/` is written as itself. A malformed escape names none either, a `%` that two hex digits do not follow or escapes whose bytes are not UTF-8, so a `%` meant literally is written `%25`. One written without it was left as written: `rehypeBase` (docs/src/base.mjs) puts under the base a Markdown link or image, a URL attribute of an element in an `.mdx` page, a hero action, `prev` and `next`, and its doc comment lists what it does not read. Write the URL as a Markdown link or image, or as HTML in an `.mdx` page. Whatever else writes one (a component or the config for a URL of its own, a JSX expression, another frontmatter field) passes it through `withBase` (same file), once: a URL attribute a component receives as a string is already under the base.',
        'index.html: poster="/p.png"',
        'index.html: src="/main/main/t.svg"',
        'index.html: href="/main/x%2F"',
        'index.html: src="/main/100%.png"',
      ].join('\n'),
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
