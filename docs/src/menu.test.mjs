import { test } from 'node:test';
import assert from 'node:assert/strict';
import { menuIn, menuOn } from './menu.mjs';
import { pageIds } from './pages.mjs';

const group = (label, items = [{ autogenerate: { directory: label.toLowerCase() } }]) => ({ label, items });
const groups = (count) => Array.from({ length: count }, (_, n) => group(`G${n + 1}`));
const refuses = (menu, message, pages = []) => assert.throws(() => menuIn(menu, pages), { name: 'Error', message });
const notAGroup = (n) => `the menu's entry ${n} is not a group: every row of the menu is \`{ label, items }\`, a section and its pages (docs/STYLE.md §H)`;
const twice = (label) => `the menu holds two groups labelled \`${label}\`: a group is one row`;
const nested = (label, inner) => `the menu's group \`${label}\` holds a group, \`${inner}\`: the menu is two levels, a group and its pages (docs/STYLE.md §H)`;
const tooMany = (count) => `the menu holds ${count} groups, and at most 12: a page joins the group of what its reader does, never a group of its own (docs/STYLE.md §H)`;
const below = (label, folder, page) => `the menu's group \`${label}\` autogenerates \`${folder}/\`, and the page \`${page}\` stands in a folder below it, which the menu would render as a group inside the group: the menu is two levels, a group and its pages (docs/STYLE.md §H) — move the page up into \`${folder}/\`, or into a folder of its own that a group autogenerates`;
const folder = (directory) => ({ autogenerate: { directory } });
const listedTwice = (page, first, second) => `the menu lists the page \`${page}\` twice, by ${first} and by ${second}: a page stands in the menu once (docs/STYLE.md §H) — drop one of the two`;
const byFolder = (directory, label) => `the folder \`${directory}/\` in \`${label}\``;
const bySlug = (slug, label) => `the slug \`${slug}\` in \`${label}\``;
const nowhere = (page, slug) => `the menu lists the page \`${page}\` nowhere: a page stands in the menu once, by its slug (\`${slug}\`) or in a folder a group autogenerates (docs/STYLE.md §H) — list it in the group of what its reader does`;
const link = (href, isCurrent = false) => ({ type: 'link', label: href, href, isCurrent, badge: undefined, attrs: {} });
const rendered = (label, entries) => ({ type: 'group', label, entries, collapsed: false, badge: undefined });
const third = (label, inner, href) => `the menu's group \`${label}\` renders a group inside it, \`${inner}\`, holding \`${href}\`: the menu is two levels, a group and its pages (docs/STYLE.md §H) — a page in a folder below one the group autogenerates renders so: move it up into that folder, or into a folder of its own that a group autogenerates`;
const linkedTwice = (href, first, second) => `the menu links \`${href}\` twice, in \`${first}\` and in \`${second}\`: a page stands in the menu once (docs/STYLE.md §H) — drop one of the two items of docs/astro.config.mjs listing it`;
const linkedNowhere = (file) => `the menu links the page \`${file}\` nowhere: a page stands in the menu once, named by its slug or in a folder a group autogenerates (docs/STYLE.md §H) — list it in docs/astro.config.mjs, in the group of what its reader does`;
const stopsOn = (sidebar, message, id = 'x', file = 'src/content/docs/x.mdx') => assert.throws(() => menuOn(sidebar, id, file), { name: 'Error', message });

test('a menu of twelve groups is returned as it is written, an empty one too', () => {
  const menu = groups(12);
  assert.equal(menuIn(menu, []), menu);
  const empty = [];
  assert.equal(menuIn(empty, []), empty);
});

test('a thirteenth group is refused', () => {
  refuses(groups(13), tooMany(13));
});

test('a top-level entry that is not a group is refused by its place', () => {
  for (const entry of [{ label: 'A', slug: 'a' }, 'a', { label: 'A' }, { items: [] }, null]) {
    refuses([group('G1'), entry], notAGroup(2));
  }
});

test('two groups under one label are refused', () => {
  refuses([group('A'), group('B'), group('A')], twice('A'));
});

test('a group inside a group is refused, naming both, and a page or a folder passes', () => {
  refuses([{ label: 'A', items: [{ label: 'B', items: [] }] }], nested('A', 'B'));
  const menu = [{ label: 'A', items: [{ autogenerate: { directory: 'a' } }, { label: 'B', slug: 'b' }] }];
  assert.equal(menuIn(menu, []), menu);
});

test("the first fault in the menu's order is the one named, a walk fault ahead of the count", () => {
  refuses([group('A'), 'a', group('A')], notAGroup(2));
  refuses([group('A'), group('A'), 'a'], twice('A'));
  const menu = groups(13);
  menu[1] = group('G2', [{ label: 'Inner', items: [] }]);
  refuses(menu, nested('G2', 'Inner'));
  refuses([group('A', [folder('a'), { label: 'B', items: [] }])], nested('A', 'B'), ['a/b/c.mdx']);
  refuses([group('A', [folder('a')]), 'a'], below('A', 'a', 'a/b/c.mdx'), ['a/b/c.mdx']);
  refuses([group('A', [folder('b'), folder('a')])], below('A', 'b', 'b/x/y.mdx'), ['a/x/y.mdx', 'b/x/y.mdx']);
  refuses(groups(13), below('G2', 'g2', 'g2/x/y.mdx'), ['g2/x/y.mdx']);
  refuses(
    [group('A', [folder('a')]), group('B', [{ slug: 'a/x' }, folder('b')])],
    listedTwice('a/x.mdx', byFolder('a', 'A'), bySlug('a/x', 'B')),
    ['a/x.mdx', 'b/c/d.mdx'],
  );
  const thirteen = groups(13);
  thirteen[12] = group('G13', [folder('g1')]);
  refuses(thirteen, listedTwice('g1/x.mdx', byFolder('g1', 'G1'), byFolder('g1', 'G13')), ['g1/x.mdx']);
  refuses([group('A'), group('A')], twice('A'), ['x.mdx']);
  refuses(groups(13), nowhere('x.mdx', 'x'), ['x.mdx']);
});

test('a page in a folder below an autogenerated one is refused, naming the group, the folder and the page', () => {
  const queue = [group('Background work', [folder('queue')])];
  refuses(queue, below('Background work', 'queue', 'queue/drivers/sqs.mdx'), ['queue/index.mdx', 'queue/wiring.mdx', 'queue/drivers/sqs.mdx']);
  refuses(queue, below('Background work', 'queue', 'queue/drivers/index.mdx'), ['queue/drivers/index.mdx']);
  refuses(
    [group('Security', [folder('security/authentication')])],
    below('Security', 'security/authentication', 'security/authentication/oauth/pkce.mdx'),
    ['security/index.mdx', 'security/authentication/jwt.mdx', 'security/authentication/oauth/pkce.mdx'],
  );
  refuses([group('A', [folder('/queue/')])], below('A', 'queue', 'queue/a/b.mdx'), ['queue/a/b.mdx']);
  refuses([group('A', [folder('')])], below('A', '', 'a/b.mdx'), ['a.mdx', 'a/b.mdx']);
});

test("a folder's own pages pass, as do a sibling folder's and a folder named by slug alone", () => {
  const menu = [
    group('Start here', [{ label: 'Introduction', slug: 'index' }]),
    group('Data', [folder('redis'), folder('redis-queue'), { label: 'Notes', slug: 'coming-from-nestjs/deep/page' }]),
    group('Security', [{ label: 'Overview', slug: 'security' }, folder('security/authentication'), 'security/authorization/scopes']),
  ];
  const pages = [
    '404.md',
    'index.mdx',
    'redis/index.mdx',
    'redis/topologies.mdx',
    'redis-queue/index.mdx',
    'coming-from-nestjs/deep/page.mdx',
    'security/index.mdx',
    'security/authentication/jwt.mdx',
    'security/authorization/scopes.md',
  ];
  assert.equal(menuIn(menu, pages), menu);
  refuses(
    [group('Data', [folder('redis'), folder('redis-queue')])],
    below('Data', 'redis-queue', 'redis-queue/deep/page.mdx'),
    ['redis/index.mdx', 'redis-queue/deep/page.mdx'],
  );
});

test('a label over an autogenerated folder is a group inside a group', () => {
  refuses([{ label: 'A', items: [{ label: 'B', autogenerate: { directory: 'b' } }] }], nested('A', 'B'));
});

test('a page two items list is refused, naming both items and their groups', () => {
  refuses(
    [group('Data', [folder('redis')]), group('Background work', [folder('redis')])],
    listedTwice('redis/index.mdx', byFolder('redis', 'Data'), byFolder('redis', 'Background work')),
    ['redis/index.mdx'],
  );
  refuses(
    [group('Background work', [folder('queue'), { label: 'Wiring', slug: 'queue/wiring' }])],
    listedTwice('queue/wiring.mdx', byFolder('queue', 'Background work'), bySlug('queue/wiring', 'Background work')),
    ['queue/index.mdx', 'queue/wiring.mdx'],
  );
  refuses(
    [group('A', [{ slug: 'queue' }]), group('B', [folder('queue')])],
    listedTwice('queue/index.mdx', bySlug('queue', 'A'), byFolder('queue', 'B')),
    ['queue/wiring.mdx', 'queue/index.mdx'],
  );
  refuses(
    [group('A', [{ label: 'Glossary', slug: 'glossary' }, 'glossary'])],
    listedTwice('glossary.mdx', bySlug('glossary', 'A'), bySlug('glossary', 'A')),
    ['glossary.mdx'],
  );
  refuses(
    [group('A', [{ slug: 'index' }]), group('B', [folder('')])],
    listedTwice('index.mdx', bySlug('index', 'A'), byFolder('', 'B')),
    ['index.mdx'],
  );
  refuses([group('A', [folder('/redis/'), folder('redis')])], listedTwice('redis/a.md', byFolder('redis', 'A'), byFolder('redis', 'A')), ['redis/a.md']);
  refuses(
    [group('A', [folder('redis'), folder('redis')])],
    listedTwice('redis/b.mdx', byFolder('redis', 'A'), byFolder('redis', 'A')),
    ['redis/b.mdx', 'redis/a.mdx'],
  );
});

test("a page one item lists passes: a sibling folder's, the page at a folder's own path, two files of one id", () => {
  const sibling = [group('A', [folder('redis'), folder('redis-queue'), { slug: 'redis' }])];
  assert.equal(menuIn(sibling, ['redis.mdx', 'redis/topologies.mdx', 'redis-queue/index.mdx']), sibling);
  const oneId = [group('A', [{ slug: 'a' }])];
  assert.equal(menuIn(oneId, ['a.md', 'a.mdx', 'a/index.mdx']), oneId);
});

test('a page no item lists is refused, naming the page and its slug, but the error page', () => {
  refuses(
    [group('Security', [{ label: 'Overview', slug: 'security' }, folder('security/authentication')])],
    nowhere('security/sessions.mdx', 'security/sessions'),
    ['security/index.mdx', 'security/authentication/jwt.mdx', 'security/sessions.mdx'],
  );
  refuses([group('A', [folder('a')])], nowhere('changelog.mdx', 'changelog'), ['a/index.mdx', 'changelog.mdx']);
  refuses([group('A', [folder('a')])], nowhere('b/index.mdx', 'b'), ['a/x.mdx', 'b/index.mdx']);
  refuses([group('A', [folder('redis')])], nowhere('redis.mdx', 'redis'), ['redis/topologies.mdx', 'redis.mdx']);
  refuses([group('A', [{ label: 'Glossary', link: '/glossary/' }])], nowhere('glossary.mdx', 'glossary'), ['glossary.mdx']);
  refuses([group('A', [folder('a')])], nowhere('z.mdx', 'z'), ['z.mdx', 'b.mdx']);
  const menu = [group('A', [folder('a')])];
  assert.equal(menuIn(menu, ['404.md', 'a/x.mdx']), menu);
  assert.equal(menuIn(menu, ['404.mdx', 'a/x.mdx']), menu);
});

test('a slug names a page by the id pageIds gives it', () => {
  const ids = pageIds({});
  for (const entry of ['index.mdx', 'a.md', 'b/index.mdx', 'b/c.mdx', 'b/reindex.mdx', 'd/e/index.md']) {
    const menu = [group('A', [{ slug: ids({ entry, base: new URL('file:///nestrs-menu/'), data: {} }) }])];
    assert.equal(menuIn(menu, [entry]), menu, entry);
  }
});

test('a menu linking the page once is returned as Starlight computed it', () => {
  const sidebar = [
    rendered('Start here', [link('/', true), link('/why/')]),
    rendered('Data', [link('/redis/'), link('/redis-queue/')]),
    rendered('A', [link('/glossary/'), link('/glossary/#terms')]),
  ];
  assert.equal(menuOn(sidebar, '', 'src/content/docs/index.mdx'), sidebar);
});

test('a group Starlight renders inside a group is refused, naming both and the first page it holds', () => {
  stopsOn(
    [rendered('Background work', [link('/queue/', true), rendered('drivers', [link('/queue/drivers/sqs/'), link('/queue/drivers/kafka/')])])],
    third('Background work', 'drivers', '/queue/drivers/sqs/'),
  );
  stopsOn([rendered('A', [rendered('b', [rendered('c', [link('/a/b/c/x/', true)])])])], third('A', 'b', '/a/b/c/x/'));
});

test('a place the menu links twice is refused, naming both groups, whatever page is rendered', () => {
  stopsOn(
    [rendered('Data', [link('/redis/')]), rendered('Background work', [link('/x/', true), link('/redis/')])],
    linkedTwice('/redis/', 'Data', 'Background work'),
  );
  stopsOn([rendered('A', [link('/glossary/', true), link('/glossary')])], linkedTwice('/glossary', 'A', 'A'));
  stopsOn([rendered('Start here', [link('/', true), link('/')])], linkedTwice('/', 'Start here', 'Start here'));
});

test('a page the menu links nowhere is refused by its file, but the error page', () => {
  const menu = [rendered('Security', [link('/security/'), link('/security/add-login/')])];
  stopsOn(menu, linkedNowhere('src/content/docs/security/sessions.mdx'), 'security/sessions', 'src/content/docs/security/sessions.mdx');
  assert.equal(menuOn(menu, '404', 'src/content/docs/404.md'), menu);
  assert.equal(menuOn([], '404', 'src/content/docs/404.md').length, 0);
  stopsOn([], linkedNowhere('src/content/docs/index.mdx'), '', 'src/content/docs/index.mdx');
});

test("the first fault in the menu's order is the one named, ahead of the page linked nowhere", () => {
  stopsOn([rendered('A', [link('/x/'), link('/x/')]), rendered('B', [rendered('g', [link('/b/g/y/')])])], linkedTwice('/x/', 'A', 'A'));
  stopsOn([rendered('A', [link('/x/'), link('/x/'), rendered('g', [link('/a/g/y/')])])], third('A', 'g', '/a/g/y/'));
  stopsOn([rendered('A', [link('/x/')]), rendered('B', [link('/x/')])], linkedTwice('/x/', 'A', 'B'));
  stopsOn([rendered('A', [rendered('g', [link('/a/g/y/')])])], third('A', 'g', '/a/g/y/'));
});
