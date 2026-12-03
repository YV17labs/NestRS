import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { createMarkdownProcessor } from '@astrojs/markdown-remark';
import {
  attributeOf,
  elementsOf,
  linksUnderBase,
  pagesIn,
  paginationUnder,
  pathUnder,
  redirectsUnder,
  refreshes,
  rehypeBase,
  straysOf,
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
});

test('any other href is left as written', () => {
  for (const href of ['https://a.b/', '//cdn.x/y', '#h', 'x/', 'mailto:a@b', undefined]) {
    assert.equal(withBase('/main/', href), href);
  }
  const expression = { type: 'mdxJsxAttributeValueExpression' };
  assert.equal(withBase('/main/', expression), expression);
});

const PAGE = 'https://nestrs.invalid/guide/page/';

test('a URL is root-absolute as the URL parser reads it', () => {
  for (const [written, served] of [
    ['\\x\\', '/main\\x\\'],
    ['\\topology.svg', '/main\\topology.svg'],
    [' /x/ ', ' /main/x/ '],
    ['\t/x/', '\t/main/x/'],
    ['\u0001/x/', '\u0001/main/x/'],
    ['/\t', '/main/\t'],
    ['/ /a.b/', '/main/ /a.b/'],
    ['/my page/', '/main/my page/'],
    ['https:/x/', 'https:/main/x/'],
    ['HTTPS:\\x\\', 'HTTPS:/main\\x\\'],
    ['ht\ttps:/x/', 'ht\ttps:/main/x/'],
    [' https:/x/', ' https:/main/x/'],
  ]) {
    assert.equal(withBase('/main/', written), served, JSON.stringify(written));
    assert.equal(withBase('/', written), written, JSON.stringify(written));
    const [before, after] = [new URL(written, PAGE), new URL(served, PAGE)];
    assert.equal(after.origin, before.origin, JSON.stringify(written));
    assert.equal(after.pathname, '/main' + before.pathname, JSON.stringify(written));
  }
  for (const href of [
    '/\\a.b/',
    '\\/a.b/',
    '\\\\a.b/',
    '/\t/a.b/',
    '/\n\\a.b/',
    '/\r\n/a.b/',
    ' //a.b/',
    'https://a.b/',
    'https:/\\a.b/',
    'https:\\\\a.b/',
    'HTTPS:/\t/a.b/',
  ]) {
    assert.equal(withBase('/main/', href), href, JSON.stringify(href));
    assert.equal(new URL(href, PAGE).host, 'a.b', JSON.stringify(href));
  }
  for (const href of ['/\\', '//', 'http:/x/', 'https:x/', 'https:#h', 'https:', 'xhttps:/x/']) {
    assert.equal(withBase('/main/', href), href, href);
  }
  assert.equal(new URL('http:/x/', PAGE).host, 'x');
  assert.equal(new URL('https:x/', PAGE).pathname, '/guide/page/x/');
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

const raw = (value) => ({ type: 'raw', value });
// The children of one paragraph after the rewrite under /main/, each as its text.
const inParagraph = (...children) => {
  const t = { type: 'root', children: [{ type: 'element', tagName: 'p', properties: {}, children }] };
  rehypeBase('/main/')(t, undefined);
  return children.map((node) => node.value);
};

test('rehypeBase puts the href of an HTML element a .md page writes under the base', () => {
  assert.equal(rawUnder('/main/', '<a href="/getting-started/">Start</a>'), '<a href="/main/getting-started/">Start</a>');
  assert.equal(rawUnder('/main/', "<a class=\"c\" HREF='/x/#h'>"), "<a class=\"c\" HREF='/main/x/#h'>");
  for (const html of ['<a href="https://a.b/">', '<a href="//cdn.x/y">', '<a href="#h">', '<a href="x/">', '<img src="x.png">']) {
    assert.equal(rawUnder('/main/', html), html);
  }
  assert.equal(rawUnder('/', '<a href="/x/">'), '<a href="/x/">');
});

test("a URL that writes the page's scheme and no host is the page's own", () => {
  assert.equal(rawUnder('/main/', '<a href="https:/getting-started/">Start</a>'), '<a href="https:/main/getting-started/">Start</a>');
  assert.equal(rawUnder('/main/', '<div style="background:url(https:/t.svg)">'), '<div style="background:url(https:/main/t.svg)">');
  assert.equal(pathUnder('/main/', 'https:/main/x/'), 'x/');
  assert.equal(pathUnder('/main/', 'HTTPS:\\main\\x\\'), 'x/');
  assert.equal(pathUnder('/main/', 'http:/main/x/'), undefined);
  const written = (path) => path === 'x/';
  assert.deepEqual(straysOf('/main/', '<a href="https:/getting-started/"><a href="https:/main/x/"><a href="https:/main/gone/">', written), [
    'href="https:/getting-started/"',
    'href="https:/main/gone/"',
  ]);
  assert.deepEqual(
    straysOf('/', '<a href="https:/x/"><a href="https:/gone/"><a href="http:/gone/"><a href="https:gone/"><a href="https://a.b/gone/">', written),
    ['href="https:/gone/"'],
  );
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

test("the rewrite reads a .md page's HTML node as the HTML Standard's parser does", () => {
  for (const html of [
    '<xmp><a href="/posts/"></xmp>',
    '<iframe><a href="/posts/"></iframe>',
    '<noembed><a href="/posts/"></noembed>',
    '<noframes><a href="/posts/"></noframes>',
    '<plaintext><a href="/posts/">',
    '<svg><![CDATA[<a href="/posts/">]]></svg>',
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
  }
  for (const [written, served] of [
    ['<xmp><a href="/posts/"></xmp><a href="/posts/">', '<xmp><a href="/posts/"></xmp><a href="/main/posts/">'],
    ['<noscript><a href="/x/"></noscript>', '<noscript><a href="/main/x/"></noscript>'],
    ['<template><a href="/x/"></template>', '<template><a href="/main/x/"></template>'],
    ['<a class="c"href="/x/">', '<a class="c"href="/main/x/">'],
    ['<a/href="/x/">', '<a/href="/main/x/">'],
    ['<a href=/x"y>', '<a href=/main/x"y>'],
    ['<a href="/x/" href="/y/">', '<a href="/main/x/" href="/y/">'],
    ['<a  href = "/x/" >', '<a  href = "/main/x/" >'],
    ['<!--><a href="/x/">-->', '<!--><a href="/main/x/">-->'],
    ['<p><a href="/x/">one<p>two', '<p><a href="/main/x/">one<p>two'],
  ]) {
    assert.equal(rawUnder('/main/', written), served, written);
    assert.equal(rawUnder('/', written), written, written);
  }
});

test('a change the built page holds as text is put back as written, and each other keeps its base', () => {
  assert.deepEqual(inParagraph(raw('<xmp>'), raw('<a href="/posts/">'), raw('</xmp>'), raw('<a href="/posts/">')), [
    '<xmp>',
    '<a href="/posts/">',
    '</xmp>',
    '<a href="/main/posts/">',
  ]);
  assert.deepEqual(inParagraph(raw('<script>'), { type: 'text', value: 'x = ' }, raw('<a href="/x/">'), raw('</script>'), raw('<a href="/y/">')), [
    '<script>',
    'x = ',
    '<a href="/x/">',
    '</script>',
    '<a href="/main/y/">',
  ]);
  assert.deepEqual(inParagraph(raw('<textarea>'), raw('<a href="/x/"></textarea><a href="/y/">')), ['<textarea>', '<a href="/x/"></textarea><a href="/main/y/">']);
  assert.deepEqual(inParagraph(raw('<xmp>'), raw('</xmpx><a href="/x/">'), raw('</xmp>'), raw('<a href="/y/">')), ['<xmp>', '</xmpx><a href="/x/">', '</xmp>', '<a href="/main/y/">']);
  assert.deepEqual(inParagraph(raw('<plaintext>'), raw('</plaintext><a href="/x/">')), ['<plaintext>', '</plaintext><a href="/x/">']);
  assert.deepEqual(inParagraph(raw('<xmp></xmp>'), raw('<a href="/x/">')), ['<xmp></xmp>', '<a href="/main/x/">']);
  assert.deepEqual(inParagraph(raw('<svg><title>'), raw('<a href="/x/">')), ['<svg><title>', '<a href="/main/x/">']);
  assert.deepEqual(inParagraph(raw('<iframe src="/d/">'), raw('<a href="/x/">'), raw('</iframe>')), ['<iframe src="/main/d/">', '<a href="/x/">', '</iframe>']);
});

test('the rewrite builds no page under /, nor for HTML holding no root-absolute URL', () => {
  // rehype-raw cannot compile an MDX element, so a tree holding one throws wherever the rewrite builds its page.
  const holding = (html) => ({ type: 'root', children: [raw(html), { type: 'mdxJsxFlowElement', name: 'X', attributes: [], children: [] }] });
  assert.throws(() => rehypeBase('/main/')(holding('<a href="/x/">'), undefined), /mdxJsxFlowElement/);
  for (const [base, html] of [
    ['/', '<a href="/x/">'],
    ['/main/', '<a href="x/"><img src="https://a.b/t.svg"> <a href="#h">'],
  ]) {
    const t = holding(html);
    assert.doesNotThrow(() => rehypeBase(base)(t, undefined), `${base} ${html}`);
    assert.deepEqual(t, holding(html));
  }
});

// A `.md` page as Astro's Markdown processor builds it under `base`, `rehypeBase` among its plugins as the config lists it.
const processors = new Map();
const pageUnder = async (base, markdown) => {
  if (!processors.has(base)) {
    processors.set(base, createMarkdownProcessor({ syntaxHighlight: false, smartypants: false, rehypePlugins: [[rehypeBase, base]] }));
  }
  return (await (await processors.get(base)).render(markdown)).code;
};

// The page `markdown` builds under /main/ and the URLs the check stops it on, once held to what the rewrite promises:
// it is the page built under / with `/main` added and nothing else, and each `/main` added is a URL the check no longer stops on.
const servedUnderMain = async (markdown) => {
  const [root, main] = [await pageUnder('/', markdown), await pageUnder('/main/', markdown)];
  assert.equal(main.replaceAll('/main/', '/'), root, markdown);
  const left = straysOf('/main/', main, ALL);
  assert.equal(main.split('/main/').length - 1, straysOf('/main/', root, ALL).length - left.length, markdown);
  return [main, left];
};

test('HTML after a raw text element that a Markdown element ended is markup, and its URL goes under the base', async () => {
  const [page, left] = await servedUnderMain('Put it in a <script> tag, as [the guide](/guide/) shows: <img src="/diagram.svg">\n');
  assert.deepEqual(left, []);
  assert.match(page, /<img src="\/main\/diagram\.svg">/);
});

test('a Markdown link or image after a raw text element that a Markdown element ended goes under the base', async () => {
  for (const markdown of [
    'A <script> and *some* text, then [the guide](/guide/).\n',
    'A <xmp> and *some* text, then [the guide](/guide/) and ![t](/t.svg).\n',
  ]) {
    const [page, left] = await servedUnderMain(markdown);
    assert.deepEqual(left, [], markdown);
    assert.match(page, /<a href="\/main\/guide\/">the guide<\/a>/, markdown);
  }
});

test('a sample a raw text element holds across HTML nodes keeps its bytes, and the link beside it follows the base', async () => {
  const [page, left] = await servedUnderMain('A sample: <xmp><a href="/posts/"></xmp> and <a href="/x/">a link</a>.\n');
  assert.deepEqual(left, []);
  assert.match(page, /<a href="\/main\/x\/">a link<\/a>/);
  assert.ok(!page.includes('/main/posts/'));
});

test('whatever rehype-raw makes of an element left open, the base goes before a URL of the built page and nowhere else', async () => {
  for (const markdown of [
    'One <xmp>\n\n<a href="/x/">two</a>\n',
    'A <script> and *some `code`* then <img src="/d.svg"> and </script> <a href="/y/">y</a>\n',
    'An <iframe src="/d/"> *left* open.\n\n<a href="/x/">two</a> and <img src="/e.svg">\n',
    '<svg viewBox="0 0 10 10">\n\n<a href="/x/"><text>x</text></a>\n\n</svg>\n',
  ]) {
    const [, left] = await servedUnderMain(markdown);
    assert.deepEqual(left, [], markdown);
  }
});

test("an inline <style>'s CSS is Markdown's text and is left for the check; a <style> block's goes under the base", async () => {
  const [, left] = await servedUnderMain('Inline: <style>.hero{background:url(/hero.svg)}</style>\n');
  assert.deepEqual(left, ['style="/hero.svg"']);
  const [page, none] = await servedUnderMain('<style>.hero{background:url(/hero.svg)}</style>\n');
  assert.deepEqual(none, []);
  assert.match(page, /url\(\/main\/hero\.svg\)/);
});

test("a <style>'s url()s go under the base together or not at all: one past the node that opens it leaves them all for the check", async () => {
  const [, left] = await servedUnderMain('<div class="hero">\n<style>\n.hero{background:url(/hero.svg)}\n\n.hero h1{background:url(/h1.svg)}\n</style>\n</div>\n');
  assert.deepEqual(left, ['style="/hero.svg"', 'style="/h1.svg"']);
  for (const whole of [
    '<div class="hero">\n<style>\n.hero{background:url(/hero.svg)}\n.hero h1{background:url(/h1.svg)}\n</style>\n</div>\n',
    '<div class="hero">\n\n<style>\n.hero{background:url(/hero.svg)}\n\n.hero h1{background:url(/h1.svg)}\n</style>\n\n</div>\n',
  ]) {
    const [page, none] = await servedUnderMain(whole);
    assert.deepEqual(none, [], whole);
    assert.match(page, /url\(\/main\/hero\.svg\)[^]*url\(\/main\/h1\.svg\)/, whole);
  }
  const [page, none] = await servedUnderMain('<div class="hero">\n<style>\n.hero{background:url(/hero.svg)}\n\n.hero h1{color:red}\n</style>\n</div>\n');
  assert.deepEqual(none, []);
  assert.match(page, /url\(\/main\/hero\.svg\)/);
});

test("an element an earlier block's open <svg> makes markup is left for the check; the <svg> in one block is read whole", async () => {
  const [, left] = await servedUnderMain('<svg viewBox="0 0 10 10">\n\n<title>See <a href="/topology/">the topology</a></title>\n\n</svg>\n');
  assert.deepEqual(left, ['href="/topology/"']);
  const [page, none] = await servedUnderMain('<svg viewBox="0 0 10 10">\n<title>See <a href="/topology/">the topology</a></title>\n</svg>\n');
  assert.deepEqual(none, []);
  assert.match(page, /<a href="\/main\/topology\/">/);
});

test("a <style> inside <math> is left as written: hast says no namespace, and MathML's is no sheet", () => {
  const html = '<math><mtext><style>a{background:url(/t.svg)}</style></mtext></math>';
  assert.equal(rawUnder('/main/', html), html);
  assert.deepEqual(straysOf('/main/', html, ALL), ['style="/t.svg"']);
});

test('the check reads a tag as the rewrite does', () => {
  for (const html of ['<!-- <a href="/x/"> -->', '<textarea><a href="/x/"></textarea>', `<a title='say href="/x/"' href="/main/y/">`]) {
    assert.deepEqual(straysOf('/main/', html, ALL), [], html);
  }
  assert.deepEqual(straysOf('/main/', "<a href='/x/'><img src=/y.png>", ALL), ['href="/x/"', 'src="/y.png"']);
});

test("a page is read as the HTML Standard's parser reads it: what it holds as text is no URL", () => {
  for (const html of [
    '<xmp><a href="/d/"></xmp>',
    '<iframe src="/main/d/"><a href="/d/">open</a></iframe>',
    '<noembed><a href="/d/"></noembed>',
    '<noframes><a href="/d/"></noframes>',
    '<plaintext><a href="/d/">',
    '<svg><![CDATA[<a href="/d/">]]></svg>',
    '<svg><foreignObject><style>a{background:url(&quot;/d.png&quot;)}</style></foreignObject></svg>',
  ]) {
    assert.deepEqual(straysOf('/main/', html, ALL), [], html);
  }
  assert.deepEqual(straysOf('/main/', '<body><noscript><img src="/d.png"></noscript>', ALL), ['src="/d.png"']);
  assert.deepEqual(straysOf('/main/', '<template><a href="/d/"></a></template>', ALL), ['href="/d/"']);
  assert.deepEqual(straysOf('/main/', '<!--><a href="/d/">-->', ALL), ['href="/d/"']);
  assert.deepEqual(straysOf('/main/', '<!-- a --!><a href="/d/">-->', ALL), ['href="/d/"']);
});

test('inside <svg> a <style> is markup: its references are decoded, and an element in it is read', () => {
  assert.deepEqual(straysOf('/main/', '<svg><style>@import url(&quot;/x.css&quot;);</style></svg>', ALL), ['style="/x.css"']);
  assert.deepEqual(straysOf('/main/', '<svg><style>a{fill:url(/p.svg#g)}<a href="/d/"></a></style></svg>', ALL), [
    'style="/p.svg#g"',
    'href="/d/"',
  ]);
});

test('an attribute is the one the parser reads, whatever separates it from the one before', () => {
  for (const html of ['<a class="c"href="/x/">', '<a/href="/x/">', "<a class='c'href='/x/'>"]) {
    assert.deepEqual(straysOf('/main/', html, () => false), ['href="/x/"'], html);
  }
  assert.deepEqual(straysOf('/main/', '<a href=/x"y>', () => false), [`href=${JSON.stringify('/x"y')}`]);
  assert.deepEqual(straysOf('/main/', '<a href="/main/x/" href="/gone/">', (path) => path === 'x/'), []);
  assert.deepEqual(straysOf('/main/', '<p><a href="/d/">one<p>two', ALL), ['href="/d/"']);
});

// The HTML Standard's attribute index: every attribute whose value is a URL, a set of URLs or image candidates. Then SVG's `xlink:href`.
const URL_ATTRIBUTES = ['action', 'cite', 'data', 'formaction', 'href', 'imagesrcset', 'itemid', 'ping', 'poster', 'src', 'srcset', 'xlink:href'];

test('every URL attribute is put under the base, and is a stray when it is not', () => {
  for (const name of URL_ATTRIBUTES) {
    const html = `<x ${name}="/u">`;
    assert.deepEqual(straysOf('/main/', html, ALL), [`${name}="/u"`]);
    assert.equal(rawUnder('/main/', html), `<x ${name}="/main/u">`);
    assert.equal(rawUnder('/', html), html);
  }
  const other = '<option value="/7.x/a/"><a data-href="/x/" constructor="/y/" title="/z/">';
  assert.deepEqual(straysOf('/main/', other, ALL), []);
  assert.equal(rawUnder('/main/', other), other);
});

test('an attribute holding several URLs is read URL by URL', () => {
  for (const [written, served] of [
    ['<img srcset="/a.png 1x, /b.png 2x">', '<img srcset="/main/a.png 1x, /main/b.png 2x">'],
    ['<img srcset="/a.png 1x,/b.png 2x">', '<img srcset="/main/a.png 1x,/main/b.png 2x">'],
    ['<img srcset="/a.png, /b.png">', '<img srcset="/main/a.png, /main/b.png">'],
    ['<img srcset="/a,b.png 480w, https://x.y/c.png 800w, d.png">', '<img srcset="/main/a,b.png 480w, https://x.y/c.png 800w, d.png">'],
    ['<link imagesrcset="/a.png 1x">', '<link imagesrcset="/main/a.png 1x">'],
    ['<a ping="/p /q https://x.y/r">', '<a ping="/main/p /main/q https://x.y/r">'],
    ['<a href=" /x/ ">', '<a href=" /main/x/ ">'],
  ]) {
    assert.equal(rawUnder('/main/', written), served);
    assert.equal(rawUnder('/', written), written);
  }
  assert.deepEqual(straysOf('/main/', '<img srcset="/main/a.png 1x, /b.png 2x"><a ping="/main/p /q" href=" /x/ ">', ALL), [
    'srcset="/b.png"',
    'ping="/q"',
    'href=" /x/ "',
  ]);
});

test('rehypeBase puts the URL attributes of an element and of an MDX element under the base', () => {
  const expression = { type: 'mdxJsxAttributeValueExpression', value: 'hero' };
  const t = {
    type: 'root',
    children: [
      { type: 'element', tagName: 'img', properties: { src: '/t.svg', srcSet: '/a.png 1x, /b.png 2x', alt: '/t', className: ['/c'] }, children: [] },
      { type: 'element', tagName: 'a', properties: { href: '/x/', ping: ['/p', 'https://x.y/'] }, children: [] },
      {
        type: 'mdxJsxFlowElement',
        name: 'video',
        attributes: [
          { type: 'mdxJsxAttribute', name: 'poster', value: '/p.png' },
          { type: 'mdxJsxAttribute', name: 'src', value: expression },
          { type: 'mdxJsxAttribute', name: 'controls', value: null },
          { type: 'mdxJsxAttribute', name: 'title', value: '/t' },
        ],
        children: [],
      },
    ],
  };
  rehypeBase('/main/')(t, undefined);
  assert.deepEqual(t.children[0].properties, { src: '/main/t.svg', srcSet: '/main/a.png 1x, /main/b.png 2x', alt: '/t', className: ['/c'] });
  assert.deepEqual(t.children[1].properties, { href: '/main/x/', ping: ['/main/p', 'https://x.y/'] });
  assert.deepEqual(
    t.children[2].attributes.map(({ value }) => value),
    ['/main/p.png', expression, null, '/t'],
  );
});

test('a CSS url() of a style attribute or of a <style> element is read URL by URL', () => {
  for (const [written, served, strays] of [
    ['<div style="background-image:url(/t.svg)">', '<div style="background-image:url(/main/t.svg)">', ['style="/t.svg"']],
    [
      `<div style='background:url("/t.svg") no-repeat, url( /u.png )'>`,
      `<div style='background:url("/main/t.svg") no-repeat, url( /main/u.png )'>`,
      ['style="/t.svg"', 'style="/u.png"'],
    ],
    [
      '<style>a{background:url("/x.png")} @import url(/y.css);</style>',
      '<style>a{background:url("/main/x.png")} @import url(/main/y.css);</style>',
      ['style="/x.png"', 'style="/y.css"'],
    ],
    [`<div style="background:url('/my page.png')">`, `<div style="background:url('/main/my page.png')">`, ['style="/my page.png"']],
    [`<style>a{background:url("/it's (1).png")}</style>`, `<style>a{background:url("/main/it's (1).png")}</style>`, [`style="/it's (1).png"`]],
    [`<div style="background:url('/x.png">`, `<div style="background:url('/main/x.png">`, ['style="/x.png"']],
  ]) {
    assert.equal(rawUnder('/main/', written), served);
    assert.equal(rawUnder('/', written), written);
    assert.deepEqual(straysOf('/main/', written, ALL), strays);
    assert.deepEqual(straysOf('/main/', served, ALL), []);
  }
  for (const html of [
    '<div style="color:red">',
    '<div style="background:url(https://a.b/x.png) url(data:image/png;base64,AAAA) url(x.png) url(#g)">',
    '<button data-code="background: url(/x.png)">',
    '<script>a = "url(/x.png)"</script>',
    '<style>a[href="/x/"] { color: red }</style>',
    '<style>a{background:url("/x.png\n)}</style>',
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
    assert.deepEqual(straysOf('/main/', html, ALL), [], html);
  }
  assert.deepEqual(straysOf('/', '<div style="background:url(&#x27;/my page.png&#x27;)">', (path) => path === 'my page.png'), []);
});

test("a <style> element's text ends at its end tag, where a url() no quote or ) closes ends too", () => {
  const written = (path) => path === 'topology.svg';
  for (const [html, served] of [
    [`<style>.hero{background:url('/topology.svg</style>`, `<style>.hero{background:url('/main/topology.svg</style>`],
    ['<style>.hero{background:url("/topology.svg</STYLE >', '<style>.hero{background:url("/main/topology.svg</STYLE >'],
    ['<style>.hero{background:url(/topology.svg</style>', '<style>.hero{background:url(/main/topology.svg</style>'],
  ]) {
    assert.equal(rawUnder('/main/', html), served);
    assert.equal(rawUnder('/', html), html);
    assert.deepEqual(straysOf('/', html, written), [], html);
    assert.deepEqual(straysOf('/main/', served, written), [], served);
  }
  assert.deepEqual(straysOf('/', `<style>a{background:url('/gone.png</style><a href="/topology.svg">`, written), ['style="/gone.png"']);
});

test('a url() holding a CSS escape is left as written, and is no stray', () => {
  for (const html of [
    '<div style="background:url(\\/x.png) url(/\\78.png) url(\\78.png)">',
    '<style>a{background:url(/a\\)b.png)} b{background:url("\\2f x.png")}</style>',
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
    assert.deepEqual(straysOf('/main/', html, () => false), [], html);
  }
});

test('a CSS string outside url(), an SVG presentation attribute, srcdoc and an obsolete attribute are no URL', () => {
  for (const html of [
    '<style>@import "/x.css"; a{background:image-set("/x.png" 1x)}</style>',
    `<div style='background:image-set("/x.png" 1x); content:"/x/"'>`,
    '<svg><rect fill="url(/p.svg#g)" stroke="url(/q.svg#g)" clip-path="url(/c.svg#c)" mask="url(/m.svg#m)"/></svg>',
    `<iframe srcdoc="<a href='/x/'>"></iframe><iframe srcdoc="/x/ is text"></iframe>`,
    '<body background="/b.png"><img longdesc="/d.html">',
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
    assert.deepEqual(straysOf('/main/', html, () => false), [], html);
  }
});

test("a refresh pragma's URL is read, and no other content", () => {
  for (const [written, served] of [
    ['<meta http-equiv="refresh" content="0;url=/a/">', '<meta http-equiv="refresh" content="0;url=/main/a/">'],
    [`<meta content='5; URL="/a/"' http-equiv=refresh>`, `<meta content='5; URL="/main/a/"' http-equiv=refresh>`],
    ['<meta http-equiv="Refresh" content="0, /a/">', '<meta http-equiv="Refresh" content="0, /main/a/">'],
  ]) {
    assert.equal(rawUnder('/main/', written), served);
    assert.equal(rawUnder('/', written), written);
    assert.deepEqual(straysOf('/main/', written, ALL), ['content="/a/"']);
    assert.deepEqual(straysOf('/main/', served, ALL), []);
  }
  for (const html of [
    '<meta http-equiv="refresh" content="30">',
    '<meta http-equiv="refresh" content="0;url=https://a.b/">',
    '<meta http-equiv="content-language" content="0;url=/x/">',
    '<meta name="description" content="0;url=/x/">',
    '<meta property="og:image:width" content="1280">',
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
    assert.deepEqual(straysOf('/main/', html, ALL), [], html);
  }
});

test("a refresh pragma's URL is read as HTML's shared declarative refresh steps read it", () => {
  const meta = (content) => `<meta http-equiv="refresh" content="${content}">`;
  for (const [written, served] of [
    ['0 /a/', '0 /main/a/'],
    ['.5;url=/a/', '.5;url=/main/a/'],
    ['1.5.2,/a/', '1.5.2,/main/a/'],
    ["0;\n URL = '/a/' then text", "0;\n URL = '/main/a/' then text"],
    ["0;'/a/'", "0;'/main/a/'"],
    ['0; /my page/', '0; /main/my page/'],
  ]) {
    assert.equal(rawUnder('/main/', meta(written)), meta(served), written);
    assert.equal(rawUnder('/', meta(written)), meta(written), written);
    assert.deepEqual(straysOf('/main/', meta(served), ALL), [], served);
    assert.equal(straysOf('/main/', meta(written), ALL).length, 1, written);
  }
  assert.deepEqual(straysOf('/main/', meta('0; /main/my page/'), (path) => path === 'my page/'), []);
  for (const content of ['-1;url=/x/', '0x;url=/x/', '0/x/', '0;u/x/', '0;url /x/', '0;url=x/', '5']) {
    assert.equal(rawUnder('/main/', meta(content)), meta(content), content);
    assert.deepEqual(straysOf('/main/', meta(content), () => false), [], content);
  }
});

test('rehypeBase puts a style url() and an xlink:href of an element and of an MDX element under the base', () => {
  const style = { type: 'mdxJsxAttributeValueExpression', value: '{ background: "url(/e.png)" }' };
  const t = {
    type: 'root',
    children: [
      { type: 'element', tagName: 'use', properties: { xLinkHref: '/i.svg#a', style: 'mask:url(/m.svg)' }, children: [] },
      {
        type: 'mdxJsxFlowElement',
        name: 'use',
        attributes: [
          { type: 'mdxJsxAttribute', name: 'xlinkHref', value: '/i.svg#a' },
          { type: 'mdxJsxAttribute', name: 'xlink:href', value: '/j.svg' },
          { type: 'mdxJsxAttribute', name: 'style', value: 'background:url(/b.png)' },
          { type: 'mdxJsxAttribute', name: 'style', value: style },
        ],
        children: [],
      },
      {
        type: 'mdxJsxFlowElement',
        name: 'meta',
        attributes: [
          { type: 'mdxJsxAttribute', name: 'http-equiv', value: 'refresh' },
          { type: 'mdxJsxAttribute', name: 'content', value: '0;url=/x/' },
        ],
        children: [],
      },
    ],
  };
  rehypeBase('/main/')(t, undefined);
  assert.deepEqual(t.children[0].properties, { xLinkHref: '/main/i.svg#a', style: 'mask:url(/main/m.svg)' });
  assert.deepEqual(
    t.children[1].attributes.map(({ value }) => value),
    ['/main/i.svg#a', '/main/j.svg', 'background:url(/main/b.png)', style],
  );
  assert.deepEqual(
    t.children[2].attributes.map(({ value }) => value),
    ['refresh', '0;url=/x/'],
  );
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
  ]) {
    assert.equal(pathUnder('/main/', url), path, url);
  }
  for (const url of ['/x/', '/main', '/mainly/', '/main/../x/', '/main/%zz']) {
    assert.equal(pathUnder('/main/', url), undefined, url);
  }
  assert.equal(pathUnder('/', '/'), '');
  assert.equal(pathUnder('/', '/x/'), 'x/');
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
  assert.equal(pathUnder('/main/', '\\main\\x\\'), 'x/');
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
});

test("a .md page's HTML and the check read a URL as the URL parser does", () => {
  for (const [written, served] of [
    ['<img src="\\topology.svg">', '<img src="/main\\topology.svg">'],
    ['<a href="/my page/">', '<a href="/main/my page/">'],
    ["<a href='\t/x/\n'>", "<a href='\t/main/x/\n'>"],
  ]) {
    assert.equal(rawUnder('/main/', written), served);
    assert.equal(rawUnder('/', written), written);
  }
  for (const html of ['<a href="/\\a.b/">', '<a href="\\\\a.b/">', '<a href="/\t/a.b/">', '<a href="/\n\\a.b/">', '<img srcset="/\\a.b/c.png 1x">']) {
    assert.equal(rawUnder('/main/', html), html, html);
    assert.deepEqual(straysOf('/main/', html, () => false), [], html);
    assert.deepEqual(straysOf('/', html, () => false), [], html);
  }
  const written = (path) => ['', 'x/', 'topology.svg', 'my page/'].includes(path);
  assert.deepEqual(
    straysOf('/', '<a href="/\\a.b/"><img src="\\topology.svg"><img src="\\gone.svg"><a href="/ /x/"><a href="/my page/"><a href="/my">', written),
    ['src="\\\\gone.svg"', 'href="/ /x/"', 'href="/my"'],
  );
  assert.deepEqual(straysOf('/main/', '<img src="/main\\topology.svg"><img src="\\topology.svg">', written), ['src="\\\\topology.svg"']);
});

test('the check reads an attribute as its serializer wrote it, character references decoded', () => {
  // Astro writes `&` and `"` as `&amp;` and `&quot;`; rehype-stringify writes `&`, `"` and `'` in hexadecimal.
  for (const [html, strays] of [
    ['<meta http-equiv="refresh" content="0;url=&quot;/gone/&quot;">', ['content="/gone/"']],
    ['<meta http-equiv="refresh" content="0;url=&#x27;/gone/&#x27;">', ['content="/gone/"']],
    ['<meta http-equiv="refresh" content="0;url=&#x22;/gone/&#x22; then text">', ['content="/gone/"']],
    ['<div style="background:url(&#x27;/gone.png&#x27;)">', ['style="/gone.png"']],
    ['<div style="background:url(&#x22;/gone.png&#x22;)">', ['style="/gone.png"']],
    ['<div style="background:url(&quot;/gone.png&quot;)">', ['style="/gone.png"']],
    ['<div style="background:url(&apos;/gone.png&apos;)">', ['style="/gone.png"']],
    ['<meta http-equiv="refresh" content="0;url=&apos;/gone/&apos;">', ['content="/gone/"']],
    ['<a href="/a&lt;b&gt;/">', ['href="/a<b>/"']],
    ['<a href="&#47;gone/">', ['href="/gone/"']],
    ['<a href="&#47gone/">', ['href="/gone/"']],
    ['<a href=&#x2F;gone/>', ['href="/gone/"']],
    ['<a href="/a&amp;b/"><a href="/a&#x26;b/"><a href="/it&#x27;s/">', ['href="/a&b/"', 'href="/a&b/"', `href="/it's/"`]],
  ]) {
    assert.deepEqual(straysOf('/', html, () => false), strays, html);
    assert.deepEqual(straysOf('/main/', html, ALL), strays, html);
  }
  assert.deepEqual(
    straysOf('/', '<a href="/a&amp;b/"><a href="/it&#x27;s/#h"><a href="/it&apos;s/"><a href="/a&lt;b&gt;/">', (path) =>
      ['a&b/', "it's/", 'a<b>/'].includes(path),
    ),
    [],
  );
  assert.deepEqual(straysOf('/', '<a href="/a&#0;/"><a href="/a&#xD800;/"><a href="/a&#x110000;/">', (path) => path === 'a�/'), []);
});

test('a numeric reference to 0x80 through 0x9F is read through Windows-1252, as HTML reads it', () => {
  // HTML, "numeric character reference end state": what each number from 0x80 to 0x9F reads, in order. The five its
  // table does not list (0x81, 0x8D, 0x8F, 0x90, 0x9D) are their own code point.
  const READ =
    '€\u0081‚ƒ„…†‡ˆ‰Š‹Œ\u008dŽ\u008f' +
    '\u0090‘’“”•–—˜™š›œ\u009džŸ';
  assert.equal(READ.length, 32);
  const html = [...READ].map((_, i) => `<a href="/a&#x${(0x80 + i).toString(16)};/"><a href="/a&#${0x80 + i};/">`).join('');
  const asked = [];
  assert.deepEqual(straysOf('/', html, (path) => asked.push(path) > 0), []);
  assert.deepEqual(asked, [...READ].flatMap((read) => [`a${read}/`, `a${read}/`]));
  assert.deepEqual(straysOf('/', '<img src="/&#x80;.svg">', (path) => path === '€.svg'), []);
  assert.deepEqual(straysOf('/', '<img src="/&#x9F;.svg">', (path) => path === '�.svg'), ['src="/Ÿ.svg"']);
});

test('every character reference is decoded as HTML decodes it, a named one included', () => {
  assert.deepEqual(straysOf('/', '<a href="&sol;gone/"><a href="&QUOT;/gone/"><a href="&amp;#47;gone/">', () => false), ['href="/gone/"']);
  assert.deepEqual(straysOf('/', '<a href="/caf&eacute;/">', (path) => path === 'café/'), []);
  assert.deepEqual(straysOf('/main/', '<a href="/&sol;a.b/"><a href="/&bsol;a.b/"><a href="/&Tab;/a.b/">', () => false), []);
  assert.deepEqual(straysOf('/', '<style>a{background:url(&#x27;/x.png&#x27;)}</style>', () => false), []);
  assert.deepEqual(straysOf('/', '<meta http-equiv="&#114;efresh" content="0;url=/gone/">', () => false), ['content="/gone/"']);
});

test('a named reference that starts a host is no URL of the site, and one that starts a root is checked', () => {
  for (const html of [
    '<a href="/&sol;a.b/">',
    '<img srcset="/&sol;a.b/c.png 1x">',
    '<div style="background:url(/&sol;a.b/t.svg)">',
    '<meta http-equiv="refresh" content="0;url=/&sol;a.b/">',
  ]) {
    assert.deepEqual(straysOf('/main/', html, () => false), [], html);
  }
  assert.deepEqual(straysOf('/main/', '<a href="&sol;x/"><a href="&NewLine;/y/"><img srcset="&bsol;z.png 1x">', () => false), [
    'href="/x/"',
    'href="\\n/y/"',
    'srcset="\\\\z.png"',
  ]);
});

test('a value the parser decoded is written back whole, its URL under the base', () => {
  for (const [written, served] of [
    ['<a href="/a&amp;b/">', '<a href="/main/a&amp;b/">'],
    ["<a href='/a&amp;b/'>", '<a href="/main/a&amp;b/">'],
    ['<a href=/a&amp;b/>', '<a href="/main/a&amp;b/">'],
    ['<a href="&#47;x/">', '<a href="/main/x/">'],
    ['<a href="/caf&eacute;/">', '<a href="/main/café/">'],
    ['<a href="/say&quot;hi&quot;/">', '<a href="/main/say&quot;hi&quot;/">'],
    ['<a href="/search/?a=1&b=2">', '<a href="/main/search/?a=1&b=2">'],
    ['<a href="/search/?a=1&copy=2">', '<a href="/main/search/?a=1&copy=2">'],
    ['<a ping="/a/ /b&amp;c/">', '<a ping="/main/a/ /main/b&amp;c/">'],
    ['<img srcset="/a.png 1x, /b&amp;c.png 2x">', '<img srcset="/main/a.png 1x, /main/b&amp;c.png 2x">'],
    ['<img src="/a&amp;b.png" srcset="/c.png 1x">', '<img src="/main/a&amp;b.png" srcset="/main/c.png 1x">'],
    ['<div style="background:url(&quot;/t.svg&quot;)">', '<div style="background:url(&quot;/main/t.svg&quot;)">'],
    ['<div style="background:url(&#x27;/t.svg&#x27;)">', `<div style="background:url('/main/t.svg')">`],
    ['<div style="font-family:&quot;Inter&quot;;background:url(/t.svg)">', '<div style="font-family:&quot;Inter&quot;;background:url(/main/t.svg)">'],
    ['<meta http-equiv="refresh" content="0;url=&quot;/a/&quot;">', '<meta http-equiv="refresh" content="0;url=&quot;/main/a/&quot;">'],
    ['<meta http-equiv="refresh" content="0;url=/a/?b&amp;c">', '<meta http-equiv="refresh" content="0;url=/main/a/?b&amp;c">'],
    ['<meta http-equiv="&#82;efresh" content="0;url=/a/">', '<meta http-equiv="&#82;efresh" content="0;url=/main/a/">'],
    ['<a title="a &amp; b" href="/x/">', '<a title="a &amp; b" href="/main/x/">'],
  ]) {
    assert.equal(rawUnder('/main/', written), served, written);
    assert.equal(rawUnder('/', written), written, written);
    assert.deepEqual(straysOf('/main/', served, ALL), [], served);
  }
});

test('a URL a character reference makes a host stays as written, and is not checked', () => {
  for (const html of [
    '<a href="/&#47;a.b/">',
    '<a href="\\&#47;a.b/">',
    '<a href="/&#x5C;a.b/">',
    '<a href="/&#9;/a.b/">',
    '<a href="https:/&#47;a.b/">',
    '<a href=/&#47;a.b/>',
    '<a href="/&sol;a.b/">',
    '<a href="/&bsol;a.b/">',
    '<a href="/&Tab;/a.b/">',
    '<img srcset="/&#47;a.b/c.png 1x">',
    '<div style="background:url(/&#47;a.b/t.svg)">',
    '<meta http-equiv="refresh" content="0;url=/&#47;a.b/">',
  ]) {
    for (const base of ['/main/', '/']) {
      assert.equal(rawUnder(base, html), html, html);
      assert.deepEqual(straysOf(base, html, () => false), [], html);
    }
  }
});

test('each URL a reference makes a host is left and not checked, in every position a URL is read', () => {
  const positions = [
    (url) => `<a href="${url}">`,
    (url) => `<img srcset="${url}c.png 1x">`,
    (url) => `<div style="background:url(${url}t.svg)">`,
    (url) => `<meta http-equiv="refresh" content="0;url=${url}">`,
  ];
  for (const url of ['/&#47;a.b/', '\\&#47;a.b/', '/&#x5C;a.b/', '/&#9;/a.b/', 'https:/&#47;a.b/', '/&sol;a.b/', '/&Tab;/a.b/']) {
    for (const at of positions) {
      for (const base of ['/main/', '/']) {
        assert.equal(rawUnder(base, at(url)), at(url), at(url));
        assert.deepEqual(straysOf(base, at(url), () => false), [], at(url));
      }
    }
  }
});

test('a srcset candidate HTML drops, and a url() CSS reads as a bad URL, hold no URL', () => {
  for (const html of [
    '<img srcset="/\t/a.b/c.png 1x">',
    '<img srcset="/x.png bogus">',
    '<img srcset="/x.png 1x 2x">',
    '<img srcset="/x.png 100w 1x">',
    '<img srcset="/x.png 100h">',
    '<img srcset="/x.png 0w">',
    '<img srcset="/x.png 1x (a, /y.png)">',
    '<div style="background:url(/\t/a.b/t.svg)">',
    '<div style="background:url(/x.png y)">',
    "<div style=\"background:url(/x(y).png)\">",
    '<style>a{background:url(/x.png y)}</style>',
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
    assert.deepEqual(straysOf('/main/', html, () => false), [], html);
  }
  for (const [written, served] of [
    ['<img srcset="/a.png 100w 50h, /b.png 1.5x, /c.png .5e1x, /d.png,, /e.png">', '<img srcset="/main/a.png 100w 50h, /main/b.png 1.5x, /main/c.png .5e1x, /main/d.png,, /main/e.png">'],
    ['<img srcset="/a.png 1x , /b.png">', '<img srcset="/main/a.png 1x , /main/b.png">'],
    ['<div style="background:url( /t.svg\t)">', '<div style="background:url( /main/t.svg\t)">'],
    ['<style>a{background:url(/t.svg</style>', '<style>a{background:url(/main/t.svg</style>'],
  ]) {
    assert.equal(rawUnder('/main/', written), served, written);
    assert.deepEqual(straysOf('/main/', served, ALL), [], served);
    assert.notDeepEqual(straysOf('/main/', written, ALL), [], written);
  }
});

test("a <style>'s url()s go under the base: HTML's as raw text, SVG's when it is text alone, as written", () => {
  for (const [written, served] of [
    ['<style>a::after{content:"&amp;";background:url(/t.svg)}</style>', '<style>a::after{content:"&amp;";background:url(/main/t.svg)}</style>'],
    ['<style>a{background:url(/t.svg)}', '<style>a{background:url(/main/t.svg)}'],
    ['<svg><style>a{fill:url(/p.svg#g)}</style></svg>', '<svg><style>a{fill:url(/main/p.svg#g)}</style></svg>'],
    // An SVG `<style>` ends where whatever closes it starts: its parent's end tag, an HTML element, the end of the text.
    ['<svg><style>a{fill:url(/p.svg#g)}</svg>', '<svg><style>a{fill:url(/main/p.svg#g)}</svg>'],
    ['<svg><style>a{fill:url(/p.svg#g)}<p>x</p>', '<svg><style>a{fill:url(/main/p.svg#g)}<p>x</p>'],
    ['<svg><style>a{fill:url(/p.svg#g)}', '<svg><style>a{fill:url(/main/p.svg#g)}'],
    ['<svg><foreignObject><style>a{background:url(/t.svg)}</style></foreignObject></svg>', '<svg><foreignObject><style>a{background:url(/main/t.svg)}</style></foreignObject></svg>'],
  ]) {
    assert.equal(rawUnder('/main/', written), served, written);
    assert.equal(rawUnder('/', written), written, written);
  }
  for (const html of [
    '<svg><style>@import url(&quot;/x.css&quot;);</style></svg>',
    '<svg><style><!-- c -->a{fill:url(/p.svg#g)}</style></svg>',
    '<svg><style><![CDATA[a{fill:url(/p.svg#g)}]]></style></svg>',
  ]) {
    assert.equal(rawUnder('/main/', html), html, html);
    assert.equal(straysOf('/main/', html, ALL).length, 1, html);
  }
});

test("what reaches the rewrite parsed holds no character reference: an & there is the URL's", () => {
  const t = {
    type: 'root',
    children: [
      { type: 'element', tagName: 'a', properties: { href: '/a&b/' }, children: [] },
      { type: 'mdxJsxTextElement', name: 'a', attributes: [{ type: 'mdxJsxAttribute', name: 'href', value: '/a&amp;b/' }], children: [] },
    ],
  };
  rehypeBase('/main/')(t, undefined);
  assert.equal(t.children[0].properties.href, '/main/a&b/');
  assert.equal(t.children[1].attributes[0].value, '/main/a&amp;b/');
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
    writeFileSync(join(dir, 'index.html'), '<video poster="/p.png"></video><img src="/main/main/t.svg">');
    assert.throws(() => linksUnderBase('/main/').hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') }), {
      message: [
        '2 URL(s) name no file this build serves under `/main/`. One written under the base is dead, or carries the base twice. One written without it was left as written: `rehypeBase` (docs/src/base.mjs) puts under the base each URL a page writes as text, in its Markdown, its HTML, a string prop of an MDX element, a hero action, `prev` or `next`, and its doc comment lists what it leaves, each with how to write it. Whatever else writes a URL (a component or the config for one of its own, another frontmatter field) passes it through `withBase` (same file), once: a prop a component receives is already under the base.',
        'index.html: poster="/p.png"',
        'index.html: src="/main/main/t.svg"',
      ].join('\n'),
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
