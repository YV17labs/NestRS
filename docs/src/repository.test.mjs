import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { REPOSITORY, atRef, linksAtRef, otherRefsOf, refPathOf, rehypeRepository } from './repository.mjs';

const R = REPOSITORY;

test('a link written at HEAD goes to the ref, whatever follows it', () => {
  assert.equal(atRef('release/7.x', `${R}/tree/HEAD/demo/apps/api`), `${R}/tree/release/7.x/demo/apps/api`);
  assert.equal(atRef('main', `${R}/blob/HEAD/changelog/7.0.md`), `${R}/blob/main/changelog/7.0.md`);
  for (const [written, served] of [
    [`${R}/tree/HEAD`, `${R}/tree/main`],
    [`${R}/tree/HEAD/`, `${R}/tree/main/`],
    [`${R}/tree/HEAD/demo/charts/demo#graceful-shutdown`, `${R}/tree/main/demo/charts/demo#graceful-shutdown`],
    [`${R}/tree/HEAD#readme`, `${R}/tree/main#readme`],
    [`${R}/blob/HEAD?plain=1`, `${R}/blob/main?plain=1`],
    [`${R}/raw/HEAD/x.png`, `${R}/raw/main/x.png`],
    [`${R}/blame/HEAD/x.rs`, `${R}/blame/main/x.rs`],
    [`${R}/commits/HEAD/demo`, `${R}/commits/main/demo`],
    [`${R}/commits/HEAD`, `${R}/commits/main`],
    ['https://raw.githubusercontent.com/YV17labs/NestRS/HEAD/x.sh', 'https://raw.githubusercontent.com/YV17labs/NestRS/main/x.sh'],
  ]) {
    assert.equal(atRef('main', written), served, written);
  }
});

test('any other URL is left as written, and no other spelling of a link at HEAD is moved', () => {
  for (const url of [
    R, `${R}/`, `${R}/tree/HEADS/x`, `${R}/tree/main/x`, `${R}/tree/head/x`, `${R}/edit/HEAD/docs/`, `${R}/issues/1`,
    'https://www.github.com/YV17labs/NestRS/tree/HEAD/x', 'https://raw.githubusercontent.com/YV17labs/NestRS/main/x',
    'https://raw.githubusercontent.com/yv17labs/nestrs/HEAD/x', 'https://raw.githubusercontent.com/YV17labs/NestRS/HEADS/x',
    'http://github.com/YV17labs/NestRS/tree/HEAD/x', 'https://github.com/yv17labs/nestrs/tree/HEAD/x',
    '//github.com/YV17labs/NestRS/tree/HEAD/x', ` ${R}/tree/HEAD/x`, '/tree/HEAD/x', '/x/', '#h', '', undefined, null,
  ]) {
    assert.equal(atRef('main', url), url, JSON.stringify(url));
  }
  const expression = { type: 'mdxJsxAttributeValueExpression' };
  assert.equal(atRef('main', expression), expression);
});

const a = (href) => ({ type: 'element', tagName: 'a', properties: { href }, children: [] });
const jsx = (href) => ({ type: 'mdxJsxFlowElement', name: 'X', attributes: [{ type: 'mdxJsxAttribute', name: 'href', value: href }], children: [] });

test('rehypeRepository puts every link of a page written at HEAD at the ref, on an element and on an MDX element', () => {
  const tree = { type: 'root', children: [a(`${R}/tree/HEAD/demo`), jsx(`${R}/blob/HEAD/README.md`), a('/x/'), a('https://crates.io/')] };
  rehypeRepository('release/7.x')(tree);
  assert.equal(tree.children[0].properties.href, `${R}/tree/release/7.x/demo`);
  assert.equal(tree.children[1].attributes[0].value, `${R}/blob/release/7.x/README.md`);
  assert.equal(tree.children[2].properties.href, '/x/');
  assert.equal(tree.children[3].properties.href, 'https://crates.io/');
});

test('a URL names a file or a folder of the repository as a browser resolves it', () => {
  for (const [url, refPath] of [
    [`${R}/tree/main/demo`, 'main/demo'],
    [`${R}/blob/main/x.rs`, 'main/x.rs'],
    [`${R}/tree/HEAD`, 'HEAD'],
    [`${R}/tree/release/7.x/demo#x`, 'release/7.x/demo'],
    [`${R}/tree/v7.0.1/x?y=1`, 'v7.0.1/x'],
    [`${R}/tree`, ''],
    [`${R}/tree/`, ''],
    ['HTTP://GitHub.com/yv17labs/nestrs/tree/main/x', 'main/x'],
    ['http://github.com/YV17labs/NestRS/tree/main/x', 'main/x'],
    ['//github.com/YV17labs/NestRS/tree/main/x', 'main/x'],
    ['https://user@github.com:443/YV17labs/NestRS/tree/main/x', 'main/x'],
    [`${R}/tree/HEAD/../main/x`, 'main/x'],
    [`${R}/raw/main/x.png`, 'main/x.png'],
    [`${R}/blame/main/x.rs`, 'main/x.rs'],
    [`${R}/commits/main`, 'main'],
    ['https://www.github.com/YV17labs/NestRS/tree/main/x', 'main/x'],
    ['https://WWW.GitHub.com/yv17labs/nestrs/blob/main/x', 'main/x'],
    ['https://raw.githubusercontent.com/YV17labs/NestRS/main/x.sh', 'main/x.sh'],
    ['https://raw.githubusercontent.com/yv17labs/nestrs/release/7.x/x?token=1', 'release/7.x/x'],
    ['https://raw.githubusercontent.com/YV17labs/NestRS', ''],
  ]) {
    assert.equal(refPathOf(url), refPath, url);
  }
});

test('any other URL names none', () => {
  for (const url of [
    R, `${R}/`, `${R}/issues/1`, `${R}/edit/main/docs/`, `${R}/Tree/main/x`, `${R}/Raw/main/x`,
    'https://github.com/YV17labs/NestRS2/tree/main/x', 'https://github.com/YV17labs/tree/main',
    'https://github.com./YV17labs/NestRS/tree/main/x', 'https://www.github.com./YV17labs/NestRS/tree/main/x',
    'https://gist.github.com/YV17labs/NestRS/tree/main/x', 'https://raw.githubusercontent.com/YV17labs/NestRS2/main/x',
    'https://raw.githubusercontent.com/YV17labs', 'https://raw.githubusercontent.com./YV17labs/NestRS/main/x',
    'https://gitlab.com/YV17labs/NestRS/tree/main/x',
    'ssh://git@github.com/YV17labs/NestRS/tree/main/x', '/YV17labs/NestRS/tree/main/x', 'x/', '', 'https://[',
    undefined, null, {},
  ]) {
    assert.equal(refPathOf(url), undefined, JSON.stringify(url));
  }
});

test("a page naming a ref of its own stops the build, each link on a line, and a link at the build's own ref is one", () => {
  const expression = { type: 'mdxJsxAttributeValueExpression', value: 'x' };
  const tree = {
    type: 'root',
    children: [
      a(`${R}/tree/main/demo`),
      jsx(`${R}/blob/v7.0.1/README.md`),
      a('https://github.com/yv17labs/nestrs/tree/HEAD/x'),
      a('https://raw.githubusercontent.com/YV17labs/NestRS/main/x.sh'),
      a('https://www.github.com/YV17labs/NestRS/blame/HEAD/x.rs'),
      a(`${R}/tree/HEAD/ok`),
      a(R),
      jsx(expression),
    ],
  };
  assert.throws(() => rehypeRepository('main')(tree), {
    message:
      "5 link(s) name a file or a folder of the repository at a ref of their own. A page of a line shows that line's code: " +
      'write `https://github.com/YV17labs/NestRS/tree/HEAD/<path>` for a folder and ' +
      '`https://github.com/YV17labs/NestRS/blob/HEAD/<path>` for a file, in that spelling, and the site puts the branch ' +
      'its pages are built from where `HEAD` stands (`rehypeRepository`, docs/src/repository.mjs).\n' +
      '"https://github.com/YV17labs/NestRS/tree/main/demo"\n' +
      '"https://github.com/YV17labs/NestRS/blob/v7.0.1/README.md"\n' +
      '"https://github.com/yv17labs/nestrs/tree/HEAD/x"\n' +
      '"https://raw.githubusercontent.com/YV17labs/NestRS/main/x.sh"\n' +
      '"https://www.github.com/YV17labs/NestRS/blame/HEAD/x.rs"',
  });
  for (const ref of ['main', 'release/7.x']) {
    const clean = {
      type: 'root',
      children: [a(`${R}/tree/HEAD/ok`), a('https://raw.githubusercontent.com/YV17labs/NestRS/HEAD/x'), a(R), a(`${R}/edit/main/docs/`), jsx(expression)],
    };
    assert.doesNotThrow(() => rehypeRepository(ref)(clean), ref);
  }
});

test('a built page serves the repository at its ref alone', () => {
  const clean = [
    `<a href="${R}/tree/release/7.x/demo">`, `<a href="${R}/tree/release/7.x">`, `<a href="${R}/blob/release/7.x/README.md#top">`,
    `<a href="${R}">`, `<a href="${R}/edit/main/docs/x.mdx">`, '<a href="/x/">', `<pre><code>${R}/tree/main/x</code></pre>`,
    `<div data-code="${R}/tree/main/x"></div>`, `<!-- <a href="${R}/tree/main/x"> -->`,
    `<img src="https://raw.githubusercontent.com/YV17labs/NestRS/release/7.x/x.png">`, `<a href="${R}/commits/release/7.x">`,
  ].join('');
  assert.deepEqual(otherRefsOf('release/7.x', clean), []);
  const faulty = [
    `<a href="${R}/tree/main/demo">`, `<a href="${R}/tree/HEAD/x">`, `<a href="${R}/blob/release/7.x-old/x">`,
    `<img src="${R}/blob/main/logo.png">`, `<a href="${R}/tree/">`,
    `<img src="https://raw.githubusercontent.com/YV17labs/NestRS/HEAD/x.png">`, `<a href="https://www.github.com/YV17labs/NestRS/blame/main/x">`,
  ].join('');
  assert.deepEqual(otherRefsOf('release/7.x', faulty), [
    `href="${R}/tree/main/demo"`, `href="${R}/tree/HEAD/x"`, `href="${R}/blob/release/7.x-old/x"`,
    `src="${R}/blob/main/logo.png"`, `href="${R}/tree/"`,
    'src="https://raw.githubusercontent.com/YV17labs/NestRS/HEAD/x.png"', 'href="https://www.github.com/YV17labs/NestRS/blame/main/x"',
  ]);
  assert.deepEqual(otherRefsOf('main', `<a href="${R}/tree/main/demo">`), []);
  assert.deepEqual(otherRefsOf('main', `<a href="${R}/tree/main-old/demo">`), [`href="${R}/tree/main-old/demo"`]);
});

test('a build stops on a link into the repository at another ref, naming its file', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-repository-'));
  try {
    for (const folder of ['a', 'pagefind']) mkdirSync(join(dir, folder));
    writeFileSync(join(dir, 'index.html'), `<a href="${R}/tree/main/demo">`);
    writeFileSync(join(dir, 'a', 'index.html'), `<a href="${R}/tree/release/7.x/demo"><img src="${R}/blob/HEAD/x.png">`);
    writeFileSync(join(dir, 'pagefind', 'p.html'), `<a href="${R}/tree/main/x">`);
    const done = () => linksAtRef('release/7.x').hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    assert.throws(done, {
      message: [
        "2 URL(s) name a file or a folder of the repository at another ref than `release/7.x`, the branch this build's pages " +
          'are committed on. `rehypeRepository` (docs/src/repository.mjs) puts there a link a page writes at `HEAD`, as a ' +
          'Markdown link or as HTML in an `.mdx` page. Whatever else writes one (a component, the config, a JSX expression, ' +
          'a frontmatter field) passes it, written at `HEAD`, through `atRef` (same file) with `refOf(LINES)` ' +
          '(docs/src/lines.mjs), once. The HTML of a `.md` page is not moved: write a Markdown link, or the page as `.mdx`.',
        'a/index.html: src="https://github.com/YV17labs/NestRS/blob/HEAD/x.png"',
        'index.html: href="https://github.com/YV17labs/NestRS/tree/main/demo"',
      ].join('\n'),
    });
    writeFileSync(join(dir, 'index.html'), `<a href="${R}/tree/release/7.x/demo">`);
    writeFileSync(join(dir, 'a', 'index.html'), `<a href="${R}/tree/release/7.x/demo"><img src="${R}/blob/release/7.x/x.png">`);
    assert.doesNotThrow(done);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
