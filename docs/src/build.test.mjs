// What `astro build` does with a tree it must refuse. pages.test.mjs, redirects.test.mjs and menu.test.mjs pin each
// refusal's sentence by calling the function; a call dropped from content.config.ts, astro.config.mjs or routeData.ts
// leaves them green, so the tests here build a copy of this tree's shell (the config, public/ and src/, each page a
// stub) holding pages and redirect tables of their own: a copy at no fault builds, and one at fault ends in the
// function's sentence — before it writes a site where the function runs at config load (`refuses`), and with no claim on
// what was written where it runs as a page renders (`stops`). The first two tests hold the copy itself and the pages
// added to it, and start no Astro.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { attributeOf, elementsOf, refreshes, wordsOf } from './base.mjs';
import { menuIn, menuOn } from './menu.mjs';
import { pageIds } from './pages.mjs';
import { pagesIn } from './permalinks.mjs';
import { redirectsIn } from './redirects.mjs';
import { REPOSITORY, checkoutOf, linksAtRef, rehypeRepository } from './repository.mjs';

const DOCS = fileURLToPath(new URL('..', import.meta.url));
const PAGES = join(DOCS, 'src', 'content', 'docs');
const REDIRECTS = join(DOCS, 'src', 'redirects');
const STUB = '---\ntitle: A page\n---\n\nA page.\n';

// Under docs/, never the system's temporary folder: the copy finds `astro` in this tree's node_modules as the
// tree does, and keeps a cache of its own, where a linked node_modules would hand it the tree's (`.astro`).
// One folder, as dist/ is: a run killed before its `finally` leaves this one, and the next run replaces it.
const COPY = join(DOCS, '.build-test');
const COPY_PAGES = join(COPY, 'src', 'content', 'docs');
// The tree's config names pages of its own (the menu's slugs, the links its components write) and its checks read
// files of public/: a copy builds only with a page at each path this tree holds one, so each is a stub there.
// Beside them, one a redirect can name, in a folder the menu autogenerates: `menuOn` refuses a page no item lists.
const OLD = 'tutorial/old.mdx';
const HELD = [...pagesIn(PAGES), OLD];

/**
 * `use()` over a copy of this tree's shell at `COPY`, holding `pages`, each a path below the pages' folder and a stub
 * unless `sources` gives its text, and `tables`, `{ <section>: table }`, as its redirect tables. The copy replaces
 * whatever stood at `COPY`, and is removed once `use` ends.
 */
function overCopy(pages, tables, use, sources = {}) {
  rmSync(COPY, { recursive: true, force: true });
  try {
    mkdirSync(COPY);
    for (const file of ['astro.config.mjs', 'tsconfig.json']) cpSync(join(DOCS, file), join(COPY, file));
    cpSync(join(DOCS, 'public'), join(COPY, 'public'), { recursive: true });
    cpSync(join(DOCS, 'src'), join(COPY, 'src'), {
      recursive: true,
      filter: (from) => from !== PAGES && from !== REDIRECTS && !from.endsWith('.test.mjs'),
    });
    for (const page of pages) {
      const file = join(COPY_PAGES, page);
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, sources[page] ?? STUB);
    }
    mkdirSync(join(COPY, 'src', 'redirects'));
    for (const [section, table] of Object.entries(tables)) {
      writeFileSync(join(COPY, 'src', 'redirects', `${section}.json`), JSON.stringify(table));
    }
    return use();
  } finally {
    rmSync(COPY, { recursive: true, force: true });
  }
}

/**
 * `astro build` over a copy holding `pages`, `HELD` unless given, `sources` giving a page's text, and `config` rewriting
 * the copy's astro.config.mjs; `page` is the built `tutorial/old/index.html` and `moved` the built
 * `tutorial/moved/index.html`, each when written.
 */
function build(tables, sources = {}, pages = HELD, config = (text) => text) {
  return overCopy(pages, tables, () => {
    const file = join(COPY, 'astro.config.mjs');
    writeFileSync(file, config(readFileSync(file, 'utf8')));
    // One tree alone at `/`, whatever line the caller builds; and a build failed on purpose sends Astro's telemetry nothing.
    const env = { ...process.env, ASTRO_TELEMETRY_DISABLED: '1' };
    for (const name of ['DOCS_LINE', 'DOCS_LINES', 'DOCS_BUILT', 'ASTRO_BASE', 'ASTRO_SITE']) delete env[name];
    const run = spawnSync(process.execPath, [join(DOCS, 'node_modules', 'astro', 'bin', 'astro.mjs'), 'build'], {
      cwd: COPY,
      env,
      encoding: 'utf8',
      timeout: 120_000,
    });
    // Read before the copy is removed: whether the build went as far as writing a site, and the pages it built.
    const built = (route) => {
      const file = join(COPY, 'dist', route, 'index.html');
      return existsSync(file) ? readFileSync(file, 'utf8') : undefined;
    };
    return { ...run, site: existsSync(join(COPY, 'dist')), page: built('tutorial/old'), moved: built('tutorial/moved') };
  }, sources);
}

/** `text` with its one `from` written `to`. */
function rewritten(text, from, to) {
  assert.equal(text.split(from).length, 2, `astro.config.mjs holds \`${from}\` once`);
  return text.replace(from, to);
}

/** The sentence `refusal` throws, which its own test pins: the build is held to the function's words. */
function sentenceOf(refusal) {
  let sentence;
  assert.throws(refusal, (error) => {
    sentence = error.message;
    return true;
  });
  return sentence;
}

/** The menu a built page renders: the sidebar's top-level list. */
const menuOf = (page) =>
  elementsOf(page).find((element) => element.tagName === 'ul' && wordsOf(attributeOf(element, 'class')).includes('top-level'));

const childOf = (node, tagName) => node?.childNodes?.find((element) => element.tagName === tagName);
/** Each group of the menu a built page renders, in its order: a `<details>` the menu's list holds. */
const groupElementsOf = (page) => menuOf(page).childNodes.map((item) => childOf(item, 'details')).filter(Boolean);
/** A group's label: the text of its `<summary>`. */
const labelOf = (group) =>
  childOf(group, 'summary').childNodes.filter((node) => node.nodeName === '#text').map((node) => node.value).join('').trim();

/** The label of each group of the menu a built page renders, in its order. */
const groupsOf = (page) => groupElementsOf(page).map(labelOf);

/** The route each link below `node` leads to, in its order. */
function linksOf(node) {
  const links = [];
  const walk = (parent) => {
    for (const child of parent.childNodes ?? []) {
      if (child.tagName === 'a') links.push(attributeOf(child, 'href'));
      walk(child);
    }
  };
  walk(node);
  return links;
}

/** The route each link of the menu's group `label`, on a built page, leads to. */
const groupLinksOf = (page, label) => linksOf(groupElementsOf(page).find((group) => labelOf(group) === label));

function refuses({ status, stderr, site }, sentence) {
  assert.equal(status, 1, stderr);
  assert.ok(stderr.includes(sentence), stderr);
  assert.equal(site, false, `the build wrote a site: the refusal did not end it\n${stderr}`);
}

/** The build failed in `sentence`, each of its lines standing in the log: when in a build a page is compiled is Astro's, so whether it wrote a site is not read. */
function stops({ status, stderr }, sentence) {
  assert.equal(status, 1, stderr);
  for (const line of sentence.split('\n')) assert.ok(stderr.includes(line), `${line}\n${stderr}`);
}

/**
 * A page added to each folder of `pages`, but a folder holding a folder of pages: a group autogenerating that one would
 * render a third level, so the menu names its own pages by slug, and `menuOn` refuses a page added there (menu.test.mjs).
 */
function addedTo(pages) {
  const folders = [...new Set(pages.filter((page) => page.includes('/')).map((page) => dirname(page)))];
  return folders
    .filter((folder) => !folders.some((other) => other.startsWith(`${folder}/`)))
    .map((folder) => `${folder}/added-to-the-folder.mdx`);
}

test('the copy replaces the one a killed run left, and is gone once used', () => {
  try {
    mkdirSync(COPY_PAGES, { recursive: true });
    writeFileSync(join(COPY_PAGES, 'left.mdx'), STUB);
    overCopy(['index.mdx'], {}, () => assert.deepEqual(readdirSync(COPY_PAGES), ['index.mdx']));
    assert.equal(existsSync(COPY), false);
    assert.throws(() => overCopy([], {}, () => { throw new Error('use'); }), /^Error: use$/);
    assert.equal(existsSync(COPY), false);
  } finally {
    rmSync(COPY, { recursive: true, force: true });
  }
});

test('a page is added to each folder of pages, but a folder holding a folder of pages', () => {
  assert.deepEqual(addedTo(['index.mdx', 'security/index.mdx', 'security/add-login.mdx', 'authn/index.mdx']), [
    'security/added-to-the-folder.mdx',
    'authn/added-to-the-folder.mdx',
  ]);
  assert.deepEqual(addedTo(['security/index.mdx', 'security/authentication/jwt.mdx', 'queue/index.mdx']), [
    'security/authentication/added-to-the-folder.mdx',
    'queue/added-to-the-folder.mdx',
  ]);
});

const ADDED = addedTo(HELD);

test("a copy holding a page and a redirect to it builds, the redirect's page refreshing to it, its menu the config's groups in their order, Serving clients linking its pages in its folders' order, a page added to a folder in it", () => {
  const { status, stderr, site, page, moved } = build(
    { tutorial: { '/tutorial/moved/': '/tutorial/old/' } },
    {
      [OLD]:
        `---\ntitle: A page\n---\n\n[a folder](${REPOSITORY}/tree/HEAD/demo) and [a file](${REPOSITORY}/blob/HEAD/README.md).\n\n` +
        `See ${REPOSITORY}/tree/HEAD/demo.\n\n\`\`\`bash\ngit clone ${REPOSITORY} && cd NestRS\n\`\`\`\n`,
    },
    [...HELD, ...ADDED],
  );
  assert.equal(status, 0, stderr);
  assert.equal(site, true);
  assert.ok(moved, 'the redirect table reached no page: astro.config.mjs dropped it from `redirects`');
  assert.equal(attributeOf(elementsOf(moved).find(refreshes), 'content'), '0;url=/tutorial/old/', moved);
  assert.ok(page.includes(`${REPOSITORY}/tree/main/demo"`), page);
  assert.ok(page.includes(`${REPOSITORY}/blob/main/README.md"`), page);
  assert.ok(page.includes(`>${REPOSITORY}/tree/main/demo</a>`), page);
  assert.ok(page.includes(`data-code="git clone --branch main ${REPOSITORY} `), page);
  assert.ok(!page.includes('/HEAD'), page);
  assert.deepEqual(groupsOf(page), [
    'Start here',
    'Tutorial',
    'Fundamentals',
    'Serving clients',
    'Data',
    'Security',
    'Background work',
    'Operations',
    'Reference',
  ]);
  const added = ADDED.map((file) => `/${file.replace(/\.mdx$/, '')}/`);
  assert.deepEqual(
    groupLinksOf(page, 'Serving clients').filter((route) => !added.includes(route)),
    ['/http/', '/openapi/', '/openapi/clients/', '/static-files/', '/graphql/', '/ws/', '/mcp/'],
  );
  const links = linksOf(menuOf(page));
  const absent = added.filter((route) => !links.includes(route));
  assert.deepEqual(absent, [], 'a folder of pages alone is named by slug in the menu: a group autogenerates each');
});

test("a build holding a page at a redirected route is refused, in pageIds' sentence, ahead of the menu, which lists the page nowhere", () => {
  const tables = { changelog: { '/changelog/': '/' } };
  const read = { entry: 'changelog.mdx', base: new URL('file:///nestrs-build/'), data: {} };
  refuses(build(tables, {}, [...HELD, 'changelog.mdx']), sentenceOf(() => pageIds(redirectsIn(tables))(read)));
});

test("a build holding a redirect under a line's name is refused, in redirectsIn's sentence", () => {
  const tables = { main: { '/main/old/': '/' } };
  refuses(build(tables), sentenceOf(() => redirectsIn(tables)));
});

test("a build holding a redirect in another section's table is refused, in redirectsIn's sentence", () => {
  const tables = { old: { '/moved/': '/old/' } };
  refuses(build(tables), sentenceOf(() => redirectsIn(tables)));
});

test("a build holding a page in a folder below one the menu autogenerates is refused, in menuOn's sentence", () => {
  const page = 'queue/drivers/sqs.mdx';
  const menu = [
    {
      type: 'group',
      label: 'Background work',
      entries: [{ type: 'group', label: 'drivers', entries: [{ type: 'link', href: '/queue/drivers/sqs/', isCurrent: false }] }],
    },
  ];
  stops(build({}, {}, [...HELD, page]), sentenceOf(() => menuOn(menu, 'queue/drivers/sqs', 'x')));
});

test("a build whose menu autogenerates a folder Starlight reads as another is refused, in menuOn's sentence", () => {
  const pages = [...HELD.filter((page) => !page.startsWith('queue/')), 'queue/index.mdx'];
  const run = build({}, {}, pages, (text) =>
    rewritten(text, "{ autogenerate: { directory: 'queue' } }", "{ autogenerate: { directory: '//queue' } }"),
  );
  stops(run, sentenceOf(() => menuOn([], 'queue', 'src/content/docs/queue/index.mdx')));
});

// No group is added: `menuIn` refuses one past its bound at config load, ahead of any page.
test("a build whose menu autogenerates a folder holding no page, alone in its group, is refused, in menuOn's sentence", () => {
  const run = build({}, {}, HELD, (text) =>
    rewritten(text, "{ autogenerate: { directory: 'tutorial' } }", "{ autogenerate: { directory: 'tutorials' } }"),
  );
  stops(run, sentenceOf(() => menuOn([{ type: 'group', label: 'Tutorial', entries: [] }], 'x', 'x')));
});

test("a build whose menu names one page by two slugs is refused, in menuOn's sentence", () => {
  const item = "{ label: 'Introduction', slug: 'index' },";
  const run = build({}, {}, HELD, (text) => rewritten(text, item, `${item} { label: 'Home', slug: '' },`));
  const root = { type: 'link', href: '/', isCurrent: false };
  stops(run, sentenceOf(() => menuOn([{ type: 'group', label: 'Start here', entries: [root, root] }], '', 'x')));
});

test("a build whose menu links a place inside a page is refused, in menuOn's sentence", () => {
  const item = "{ label: 'Glossary', slug: 'glossary' },";
  const run = build({}, {}, HELD, (text) => rewritten(text, item, `${item} { label: 'Terms', link: '/glossary/#terms' },`));
  const inside = { type: 'link', href: '/glossary/#terms', isCurrent: false };
  stops(run, sentenceOf(() => menuOn([{ type: 'group', label: 'Reference', entries: [inside] }], 'x', 'x')));
});

// A canary of .claude/upstream/starlight.md: the day Starlight refuses this config itself, this test goes and `menuOn`'s refusal stays.
test("a build whose menu writes a slug on a group is refused, in menuOn's sentence", () => {
  const run = build({}, {}, HELD, (text) => rewritten(text, "{ label: 'Tutorial', items:", "{ label: 'Tutorial', slug: 'tutorial', items:"));
  stops(run, sentenceOf(() => menuOn([{ type: 'link', label: 'Tutorial', href: '/tutorial/', isCurrent: false }], 'x', 'x')));
});

test("a build whose menu writes a folder beside an item's slug is refused, in menuIn's sentence", () => {
  const item = "{ slug: 'queue', autogenerate: { directory: 'queue' } }";
  const run = build({}, {}, HELD, (text) => rewritten(text, "{ autogenerate: { directory: 'queue' } }", item));
  const menu = [{ label: 'Background work', items: [{ slug: 'queue', autogenerate: { directory: 'queue' } }] }];
  refuses(run, sentenceOf(() => menuIn(menu)));
});

// A canary of .claude/upstream/starlight.md, on the config as Starlight alone reads it, `menuIn` taken off: the day Starlight refuses
// it itself, this test goes.
test("a build whose menu Starlight alone reads links the slug's page alone, where an item writes a folder beside its slug", () => {
  const pages = [...HELD.filter((page) => !page.startsWith('queue/')), 'queue/index.mdx', 'queue/writing-a-driver.mdx'];
  const item = "{ slug: 'queue', autogenerate: { directory: 'queue' } }";
  const run = build({}, {}, pages, (text) =>
    rewritten(rewritten(text, 'sidebar: menuIn([', 'sidebar: (['), "{ autogenerate: { directory: 'queue' } }", item),
  );
  stops(run, sentenceOf(() => menuOn([], 'queue/writing-a-driver', 'src/content/docs/queue/writing-a-driver.mdx')));
});

test("a build holding a page that links the repository at a ref of its own is refused, in rehypeRepository's sentence", () => {
  // A one-tree build's ref is `main`: the link is at the build's own ref, and is refused all the same.
  const link = `${REPOSITORY}/tree/main/demo`;
  const run = build({}, { [OLD]: `---\ntitle: A page\n---\n\n[a folder](${link}).\n` });
  const tree = { type: 'root', children: [{ type: 'element', tagName: 'a', properties: { href: link }, children: [] }] };
  stops(run, sentenceOf(() => rehypeRepository('main')(tree)));
});

test("a build serving a link into the repository at another ref, or naming a path its checkout lacks, is refused, in linksAtRef's sentence", () => {
  // Expressions no rehype plugin reads: the links reach the built page as written.
  const other = `${REPOSITORY}/tree/v1/x`;
  const absent = `${REPOSITORY}/blob/main/demo`;
  const run = build({}, { [OLD]: `---\ntitle: A page\n---\n\n<a href={'${other}'}>x</a> <a href={'${absent}'}>y</a>\n` });
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-build-'));
  let sentence;
  try {
    mkdirSync(join(dir, 'tutorial', 'old'), { recursive: true });
    writeFileSync(join(dir, 'tutorial', 'old', 'index.html'), `<a href="${other}"><a href="${absent}">`);
    const checkout = checkoutOf(DOCS);
    sentence = sentenceOf(() => linksAtRef('main', checkout).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') }));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  stops(run, sentence);
});
