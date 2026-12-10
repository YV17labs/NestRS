import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import {
  REPOSITORY, absentPathsOf, atRef, checkoutOf, lineAnchorsOf, linksAtRef, otherRefsOf, refPathOf, rehypeRepository, remarkClone,
} from './repository.mjs';

const R = REPOSITORY;
const SHA = '0123456789abcdef0123456789abcdef01234567';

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

test("a link whose text is its URL, an autolink or a bare URL, shows the URL it opens", () => {
  const text = (value) => ({ type: 'text', value });
  const linked = (href, ...children) => ({ ...a(href), children });
  const written = `${R}/tree/HEAD/demo`;
  const tree = {
    type: 'root',
    children: [
      linked(written, text(written)),
      { ...jsx(written), name: 'a', type: 'mdxJsxTextElement', children: [text(written)] },
      linked(written, text('the demo')),
      linked(written, text(written), text('!')),
      linked(written, { type: 'element', tagName: 'code', properties: {}, children: [text(written)] }),
      linked(`${R}/edit/HEAD/x`, text(`${R}/edit/HEAD/x`)),
    ],
  };
  rehypeRepository('release/7.x')(tree);
  const served = `${R}/tree/release/7.x/demo`;
  assert.deepEqual(tree.children.map((node) => node.children[0].value ?? node.children[0].children[0].value), [
    served, served, 'the demo', written, written, `${R}/edit/HEAD/x`,
  ]);
});

const code = (value) => ({ type: 'code', lang: 'bash', value });

test("a clone of the repository in a code block clones the line's branch", () => {
  const tree = {
    type: 'root',
    children: [
      code(`git clone ${R} && cd NestRS/demo\nnestrs run db up`),
      { type: 'listItem', children: [code(`git clone ${R} && code NestRS\n# then:\ncd demo`)] },
      { type: 'mdxJsxFlowElement', name: 'Tabs', children: [code(`$ git  clone\thttps://github.com/yv17labs/nestrs.git x; git clone ${R}/`)] },
      code(`git clone ${R} && git checkout -b mine`),
      code('git clone https://github.com/other/repo && git clone https://github.com/YV17labs/NestRS2'),
      code(`git cloned ${R}\ngit clone`),
      { type: 'inlineCode', value: `git clone ${R}` },
    ],
  };
  remarkClone('release/7.x')(tree);
  assert.deepEqual(
    [tree.children[0], tree.children[1].children[0], tree.children[2].children[0], ...tree.children.slice(3)].map((node) => node.value),
    [
      `git clone --branch release/7.x ${R} && cd NestRS/demo\nnestrs run db up`,
      `git clone --branch release/7.x ${R} && code NestRS\n# then:\ncd demo`,
      `$ git  clone --branch release/7.x\thttps://github.com/yv17labs/nestrs.git x; git clone --branch release/7.x ${R}/`,
      `git clone --branch release/7.x ${R} && git checkout -b mine`,
      'git clone https://github.com/other/repo && git clone https://github.com/YV17labs/NestRS2',
      `git cloned ${R}\ngit clone`,
      `git clone ${R}`,
    ],
  );
});

test('a clone of the repository naming a branch of its own stops the build, each on a line', () => {
  const tree = {
    type: 'root',
    children: [
      code(`git clone --branch v7.0.1 ${R} && cd NestRS`),
      code(`git clone -b main ${R}\ngit clone --branch=main --depth 1 ${R}.git\ngit clone -bmain ${R}`),
      code('git clone -b main https://github.com/other/repo'),
    ],
  };
  assert.throws(() => remarkClone('main')(tree), {
    message:
      '4 clone(s) of the repository name a branch of their own. A page of a line clones that line\'s branch: write ' +
      '`git clone https://github.com/YV17labs/NestRS`, and the site puts `--branch` and the branch its pages are built ' +
      'from after `clone` (`remarkClone`, docs/src/repository.mjs).\n' +
      `"git clone --branch v7.0.1 ${R}"\n"git clone -b main ${R}"\n"git clone --branch=main --depth 1 ${R}.git"\n` +
      `"git clone -bmain ${R}"`,
  });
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

test("a line of a file is linked at a commit's full SHA alone: at HEAD the build stops, each link on a line", () => {
  const kept = () => [
    a(`${R}/blob/HEAD/x.rs#readme`), a(`${R}/blob/HEAD/x.rs#l10`), a(`${R}/blob/HEAD/x.rs#L`), a(`${R}/blob/${SHA}/x.rs#L10`),
    a(`${R}/tree/${SHA}/demo`),
  ];
  const tree = {
    type: 'root',
    children: [a(`${R}/blob/HEAD/x.rs#L10`), jsx(`${R}/blob/HEAD/x.rs#L10-L20`), a(`${R}/blame/HEAD/x.rs#L3C2-L4C1`), ...kept()],
  };
  assert.throws(() => rehypeRepository('main')(tree), {
    message:
      "3 link(s) at `HEAD` name a line of a file (`#L…`), which the next commit moves. A page links the file: name what it " +
      "points at in the text, or link the line at a commit's full SHA, which never moves (`rehypeRepository`, " +
      'docs/src/repository.mjs).\n' +
      '"https://github.com/YV17labs/NestRS/blob/HEAD/x.rs#L10"\n' +
      '"https://github.com/YV17labs/NestRS/blob/HEAD/x.rs#L10-L20"\n' +
      '"https://github.com/YV17labs/NestRS/blame/HEAD/x.rs#L3C2-L4C1"',
  });
  const clean = { type: 'root', children: kept() };
  rehypeRepository('release/7.x')(clean);
  assert.deepEqual(clean.children.map((node) => node.properties.href), [
    `${R}/blob/release/7.x/x.rs#readme`, `${R}/blob/release/7.x/x.rs#l10`, `${R}/blob/release/7.x/x.rs#L`,
    `${R}/blob/${SHA}/x.rs#L10`, `${R}/tree/${SHA}/demo`,
  ]);
});

test('a ref of its own is refused, and both refusals stop one build', () => {
  for (const ref of [SHA.slice(1), `${SHA}0`, SHA.toUpperCase(), `${SHA.slice(1)}g`]) {
    assert.throws(() => rehypeRepository('main')({ type: 'root', children: [a(`${R}/blob/${ref}/x.rs`)] }), /ref of their own/, ref);
  }
  assert.throws(() => rehypeRepository('main')({ type: 'root', children: [a(`${R}/tree/main/x`), a(`${R}/blob/HEAD/x#L1`)] }), (error) =>
    error.message.startsWith('1 link(s) name a file') && error.message.includes('\n1 link(s) at `HEAD` name a line'));
});

test('a built page names no line of a file at its ref, and any line at a commit', () => {
  const page = [
    `<a href="${R}/blob/release/7.x/x.rs#L3">`, `<a href="${R}/blob/release/7.x/x.rs#readme">`,
    `<a href="${R}/blob/${SHA}/x.rs#L3">`, `<a href="${R}/blob/main/x.rs#L3">`, `<a href="/x/#L3">`,
  ].join('');
  assert.deepEqual(lineAnchorsOf('release/7.x', page), [`href="${R}/blob/release/7.x/x.rs#L3"`]);
  assert.deepEqual(otherRefsOf('release/7.x', `<a href="${R}/blob/${SHA}/x">`), []);
  assert.deepEqual(otherRefsOf('release/7.x', `<a href="${R}/blob/${SHA.slice(1)}/x">`), [`href="${R}/blob/${SHA.slice(1)}/x"`]);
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

/** `use(dir)` over a fresh temporary folder, removed once `use` ends. */
function overTemporary(use) {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-repository-'));
  try {
    return use(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('a link at the ref names a path the checkout holds, a folder in `tree`, a file in `blob`, `raw` and `blame`', () => {
  overTemporary((checkout) => {
    mkdirSync(join(checkout, 'demo', 'apps'), { recursive: true });
    for (const file of ['README.md', 'a b.md', join('demo', 'Dockerfile')]) writeFileSync(join(checkout, file), '');
    symlinkSync('demo', join(checkout, 'link'));
    const at = (view, path) => `<a href="${R}/${view}/release/7.x${path}">`;
    const clean = [
      at('tree', ''), at('tree', '/'), at('tree', '/demo'), at('tree', '/demo/apps/'), at('blob', '/README.md#top'),
      at('blob', '/a%20b.md'), at('blob', '/link'), at('raw', '/README.md'), at('blame', '/demo/Dockerfile'),
      at('commits', ''), at('commits', '/demo'), at('commits', '/README.md'),
      '<img src="https://raw.githubusercontent.com/YV17labs/NestRS/release/7.x/README.md">',
      `<a href="${R}/tree/main/missing">`, `<a href="${R}/blob/${SHA}/missing">`, `<a href="${R}/tree/release/7.x-old/missing">`,
    ].join('');
    assert.deepEqual(absentPathsOf(checkout, 'release/7.x', clean), []);
    const faulty = [
      at('tree', '/demo/Dockerfile'), at('blob', '/demo'), at('blob', ''), at('tree', '/missing'), at('blob', '/readme.md'),
      at('tree', '/link'), at('blob', '/link/Dockerfile'), at('tree', '/..%2F..%2Fetc'), at('blob', '/%E0%A4%A'),
      at('commits', '/missing'), '<img src="https://raw.githubusercontent.com/YV17labs/NestRS/release/7.x/demo">',
    ].join('');
    assert.deepEqual(absentPathsOf(checkout, 'release/7.x', faulty), [
      `href="${R}/tree/release/7.x/demo/Dockerfile"`, `href="${R}/blob/release/7.x/demo"`, `href="${R}/blob/release/7.x"`,
      `href="${R}/tree/release/7.x/missing"`, `href="${R}/blob/release/7.x/readme.md"`, `href="${R}/tree/release/7.x/link"`,
      `href="${R}/blob/release/7.x/link/Dockerfile"`, `href="${R}/tree/release/7.x/..%2F..%2Fetc"`,
      `href="${R}/blob/release/7.x/%E0%A4%A"`, `href="${R}/commits/release/7.x/missing"`,
      'src="https://raw.githubusercontent.com/YV17labs/NestRS/release/7.x/demo"',
    ]);
  });
});

test('the checkout is the nearest folder holding `.git`, a worktree\'s file included', () => {
  overTemporary((dir) => {
    mkdirSync(join(dir, 'docs', '.build-test'), { recursive: true });
    assert.throws(() => checkoutOf(join(dir, 'docs', '.build-test')), /no git checkout holds/);
    writeFileSync(join(dir, '.git'), 'gitdir: elsewhere\n');
    assert.equal(checkoutOf(join(dir, 'docs', '.build-test')), dir);
    assert.equal(checkoutOf(dir), dir);
  });
});

test('a build stops on a link into the repository at another ref, naming its file', () => {
  overTemporary((temporary) => {
    const dir = join(temporary, 'site');
    const checkout = join(temporary, 'checkout');
    mkdirSync(join(checkout, 'demo'), { recursive: true });
    for (const file of ['x.png', 'x.rs']) writeFileSync(join(checkout, file), '');
    for (const folder of ['a', 'pagefind']) mkdirSync(join(dir, folder), { recursive: true });
    writeFileSync(join(dir, 'index.html'), `<a href="${R}/tree/main/demo">`);
    writeFileSync(join(dir, 'a', 'index.html'), `<a href="${R}/tree/release/7.x/demo"><img src="${R}/blob/HEAD/x.png">`);
    writeFileSync(join(dir, 'pagefind', 'p.html'), `<a href="${R}/tree/main/x">`);
    writeFileSync(join(dir, 'a', 'b.html'), `<a href="${R}/blob/release/7.x/x.rs#L3">`);
    writeFileSync(join(dir, 'a', 'c.html'), `<a href="${R}/blob/release/7.x/demo">`);
    const done = () => linksAtRef('release/7.x', checkout).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    assert.throws(done, {
      message: [
        "2 URL(s) name a file or a folder of the repository at another ref than `release/7.x`, the branch this build's pages " +
          'are committed on. `rehypeRepository` (docs/src/repository.mjs) puts there a link a page writes at `HEAD`, as a ' +
          'Markdown link or as HTML in an `.mdx` page. Whatever else writes one (a component, the config, a JSX expression, ' +
          'a frontmatter field) passes it, written at `HEAD`, through `atRef` (same file) with `refOf(LINES)` ' +
          '(docs/src/lines.mjs), once. The HTML of a `.md` page is not moved: write a Markdown link, or the page as `.mdx`.',
        'a/index.html: src="https://github.com/YV17labs/NestRS/blob/HEAD/x.png"',
        'index.html: href="https://github.com/YV17labs/NestRS/tree/main/demo"',
        "1 URL(s) name a line of a file (`#L…`) at `release/7.x`, which the next commit moves. A page links the file, or the " +
          "line at a commit's full SHA (`rehypeRepository`, docs/src/repository.mjs).",
        'a/b.html: href="https://github.com/YV17labs/NestRS/blob/release/7.x/x.rs#L3"',
        '1 URL(s) name a path at `release/7.x` that this checkout does not hold as its view shows one: `tree` a folder, ' +
          '`blob`, `raw` and `blame` a file, `commits` either, each in its case. Link the path as the line\'s branch holds ' +
          'it (`absentPathsOf`, docs/src/repository.mjs).',
        'a/c.html: href="https://github.com/YV17labs/NestRS/blob/release/7.x/demo"',
      ].join('\n'),
    });
    rmSync(join(dir, 'a', 'b.html'));
    rmSync(join(dir, 'a', 'c.html'));
    writeFileSync(join(dir, 'index.html'), `<a href="${R}/tree/release/7.x/demo">`);
    writeFileSync(join(dir, 'a', 'index.html'), `<a href="${R}/tree/release/7.x/demo"><img src="${R}/blob/release/7.x/x.png">`);
    assert.doesNotThrow(done);
  });
});
