import { test } from 'node:test';
import assert from 'node:assert/strict';
import { menuIn, menuOn } from './menu.mjs';

const group = (label, items = [{ autogenerate: { directory: label.toLowerCase() } }]) => ({ label, items });
const groups = (count) => Array.from({ length: count }, (_, n) => group(`G${n + 1}`));
const refuses = (menu, message) => assert.throws(() => menuIn(menu), { name: 'Error', message });
const notAGroup = (n) => `the menu's entry ${n} is not a group: every row of the menu is \`{ label, items }\`, a section and its pages (docs/STYLE.md §H)`;
const twice = (label) => `the menu holds two groups labelled \`${label}\`: a group is one row`;
const nested = (label, inner) => `the menu's group \`${label}\` holds a group, \`${inner}\`: the menu is two levels, a group and its pages (docs/STYLE.md §H)`;
const nestedAt = (label, n) => `the menu's group \`${label}\` holds a group, its item ${n}: the menu is two levels, a group and its pages (docs/STYLE.md §H)`;
const beside = (label, key, n) => `the menu's group \`${label}\` holds an item carrying \`${key}\` beside \`slug\`, its item ${n}: an item naming a page carries \`slug\`, \`label\`, \`badge\`, \`attrs\` and \`translations\` alone, and Starlight drops any other key unsaid (docs/STYLE.md §H) — remove \`${key}\`, or write it in an item of its own`;
const tooMany = (count) => `the menu holds ${count} groups, and at most 12: a page joins the group of what its reader does, never a group of its own (docs/STYLE.md §H)`;
const link = (href, isCurrent = false) => ({ type: 'link', label: href, href, isCurrent, badge: undefined, attrs: {} });
const rendered = (label, entries) => ({ type: 'group', label, entries, collapsed: false, badge: undefined });
const third = (label, inner, href) => `the menu's group \`${label}\` renders a group inside it, \`${inner}\`, holding \`${href}\`: the menu is two levels, a group and its pages (docs/STYLE.md §H) — a page in a folder below one the group autogenerates renders so: move it up into that folder, or into a folder of its own that a group autogenerates`;
const thirdEmpty = (label, inner) => `the menu's group \`${label}\` renders a group inside it, \`${inner}\`, holding no page: the menu is two levels, a group and its pages (docs/STYLE.md §H) — a group written among a group's items in docs/astro.config.mjs renders so: remove it`;
const linkedTwice = (href, first, second) => `the menu links \`${href}\` twice, in \`${first}\` and in \`${second}\`: a page stands in the menu once (docs/STYLE.md §H) — drop one of the two items of docs/astro.config.mjs listing it`;
const linkedNowhere = (file) => `the menu links the page \`${file}\` nowhere: a page stands in the menu once, named by its slug or in a folder a group autogenerates (docs/STYLE.md §H) — list it in docs/astro.config.mjs, in the group of what its reader does`;
const tooFew = (label, href) => `the menu's group \`${label}\` holds one page, \`${href}\`, and at least two: a group of one page is a heading over a lone item (docs/STYLE.md §H) — in docs/astro.config.mjs, a group whose items hold one page in all renders so: move them into the group of what their reader does and drop the group; so does a group autogenerating a folder that holds no page: write the folder as it stands under docs/src/content/docs`;
const tooFewEmpty = (label) => `the menu's group \`${label}\` holds no page, and at least two: a group of no page is a heading over nothing (docs/STYLE.md §H) — in docs/astro.config.mjs, a group whose \`items\` are empty renders so: drop it; so does a group autogenerating only folders that hold no page: write each folder as it stands under docs/src/content/docs`;
const notAPage = (label, href) => `the menu's group \`${label}\` links \`${href}\`, which is not a page: a group's items are pages, never a place inside a page nor off the site (docs/STYLE.md §H) — an item of docs/astro.config.mjs writing \`link\` renders so: name a page by its \`slug\`, or drop the item`;
const rowIsLink = (label, href) => `the menu's entry \`${label}\` renders a link, \`${href}\`, not a group: every row of the menu is a group and its pages (docs/STYLE.md §H) — an entry of docs/astro.config.mjs carrying \`slug\` renders so, its \`items\` dropped: remove the \`slug\`, a group naming a page among its \`items\``;
const row = (label, href, isCurrent = false) => ({ ...link(href, isCurrent), label });
const stopsOn = (sidebar, message, id = 'x', file = 'src/content/docs/x.mdx') => assert.throws(() => menuOn(sidebar, id, file), { name: 'Error', message });

test('a menu of twelve groups is returned as it is written, an empty one too', () => {
  const menu = groups(12);
  assert.equal(menuIn(menu), menu);
  const empty = [];
  assert.equal(menuIn(empty), empty);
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
  refuses([{ label: 'A', items: [{ label: 'Wiring', slug: 'queue/writing-a-driver', items: [] }] }], nested('A', 'Wiring'));
  const menu = [{ label: 'A', items: [{ autogenerate: { directory: 'a' } }, { label: 'B', slug: 'b' }] }];
  assert.equal(menuIn(menu), menu);
});

test("an entry written as a group is returned whatever else it carries, its items still walked: what it renders is menuOn's", () => {
  const menu = [{ label: 'Reference', slug: 'glossary', items: [{ autogenerate: { directory: 'cli' } }] }];
  assert.equal(menuIn(menu), menu);
  refuses([{ label: 'Reference', slug: 'glossary', items: [{ slug: 'a', autogenerate: { directory: 'a' } }] }], beside('Reference', 'autogenerate', 1));
});

test("the first fault in the menu's order is the one named, a walk fault ahead of the count", () => {
  refuses([group('A'), 'a', group('A')], notAGroup(2));
  refuses([group('A'), group('A'), 'a'], twice('A'));
  const menu = groups(13);
  menu[1] = group('G2', [{ label: 'Inner', items: [] }]);
  refuses(menu, nested('G2', 'Inner'));
});

test('a label over an autogenerated folder is a group inside a group', () => {
  refuses([{ label: 'A', items: [{ label: 'B', autogenerate: { directory: 'b' } }] }], nested('A', 'B'));
});

test("a group inside a group that carries no label is named by its place among the group's items", () => {
  refuses([{ label: 'Background work', items: [{ slug: 'queue/writing-a-driver', items: [] }] }], nestedAt('Background work', 1));
  refuses([{ label: 'A', items: ['a', { items: [] }] }], nestedAt('A', 2));
  refuses([{ label: 'A', items: ['a', 'b', { label: 5, autogenerate: { directory: 'b' } }] }], nestedAt('A', 3));
  refuses([{ label: 'A', items: ['a', { label: 'B', items: [] }] }], nested('A', 'B'));
});

test("a key beside an item's slug is refused, naming the key and the item's place, and a slug link's own keys pass", () => {
  refuses([{ label: 'Background work', items: [{ slug: 'queue', autogenerate: { directory: 'redis-queue' } }] }], beside('Background work', 'autogenerate', 1));
  refuses([{ label: 'A', items: ['a', { label: 'B', slug: 'b', link: '/b/' }] }], beside('A', 'link', 2));
  refuses([{ label: 'A', items: [{ slug: 'a', lable: 'A', collapsed: true }] }], beside('A', 'lable', 1));
  refuses([{ label: 'A', items: [{ collapsed: true, slug: 'a' }] }], beside('A', 'collapsed', 1));
  refuses([{ label: 'A', items: [{ slug: 5, autogenerate: { directory: 'a' } }] }], beside('A', 'autogenerate', 1));
  const menu = [
    {
      label: 'A',
      items: [
        'a',
        { slug: 'b' },
        { slug: 'c', label: 'C', badge: 'New', attrs: { class: 'c' }, translations: { fr: 'C' } },
        { autogenerate: { directory: 'd', collapsed: true } },
        { label: 'E', link: '/e/', badge: { text: 'x' } },
      ],
    },
  ];
  assert.equal(menuIn(menu), menu);
});

test("an item's faults are named in order, the group ahead of the key, the first item at fault ahead of a later one and of the count", () => {
  refuses([{ label: 'A', items: [{ slug: 'a', autogenerate: { directory: 'a' } }, { label: 'B', items: [] }] }], beside('A', 'autogenerate', 1));
  refuses([{ label: 'A', items: [{ label: 'B', items: [] }, { slug: 'a', autogenerate: { directory: 'a' } }] }], nested('A', 'B'));
  refuses([{ label: 'A', items: [{ label: 'B', slug: 'b', autogenerate: { directory: 'b' } }] }], nested('A', 'B'));
  refuses([{ label: 'A', items: [{ slug: 'queue/writing-a-driver', items: [] }] }], nestedAt('A', 1));
  const menu = groups(13);
  menu[1] = group('G2', [{ slug: 'a', autogenerate: { directory: 'a' } }]);
  refuses(menu, beside('G2', 'autogenerate', 1));
});

test('a menu linking the page once is returned as Starlight computed it', () => {
  const sidebar = [
    rendered('Start here', [link('/', true), link('/why/')]),
    rendered('Data', [link('/redis/'), link('/redis-queue/')]),
    rendered('A', [link('/glossary'), link('/7.x/glossary/')]),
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

test('a group Starlight renders inside a group and holding no page is refused as holding none', () => {
  stopsOn([rendered('A', [link('/x/', true), rendered('B', [])])], thirdEmpty('A', 'B'));
  stopsOn([rendered('A', [rendered('B', [rendered('C', [])])])], thirdEmpty('A', 'B'));
});

test('a row Starlight renders as a link is refused, naming its label and where it leads, whatever page is rendered', () => {
  stopsOn([rendered('Start here', [link('/', true), link('/why/')]), row('Reference', '/glossary/')], rowIsLink('Reference', '/glossary/'));
  stopsOn([row('Reference', '/glossary/', true)], rowIsLink('Reference', '/glossary/'), 'glossary', 'src/content/docs/glossary.mdx');
  stopsOn([row('Reference', '/glossary/')], rowIsLink('Reference', '/glossary/'), '404', 'src/content/docs/404.md');
});

test('a place the menu links twice is refused, naming both groups, whatever page is rendered', () => {
  stopsOn(
    [rendered('Data', [link('/redis/'), link('/seaorm/')]), rendered('Background work', [link('/x/', true), link('/redis/')])],
    linkedTwice('/redis/', 'Data', 'Background work'),
  );
  stopsOn([rendered('A', [link('/glossary/', true), link('/glossary')])], linkedTwice('/glossary', 'A', 'A'));
  stopsOn([rendered('Start here', [link('/', true), link('/')])], linkedTwice('/', 'Start here', 'Start here'));
});

test('a link that is not a page is refused, naming its group and the href as rendered, whatever page is rendered', () => {
  const start = rendered('Start here', [link('/', true), link('/why/')]);
  for (const href of [
    '/glossary/#terms',
    '/glossary/?tab=terms',
    '/#top',
    'https://example.com/releases/',
    'mailto:docs@example.com',
    '//example.com/glossary/',
  ]) {
    stopsOn([start, rendered('Reference', [link('/cli/'), link('/glossary/'), link(href)])], notAPage('Reference', href));
  }
  stopsOn(
    [rendered('Reference', [link('/glossary/', true), link('/glossary/#terms')])],
    notAPage('Reference', '/glossary/#terms'),
    'glossary',
    'src/content/docs/glossary.mdx',
  );
  stopsOn(
    [rendered('Reference', [link('/glossary/'), link('https://example.com/releases/')])],
    notAPage('Reference', 'https://example.com/releases/'),
    '404',
    'src/content/docs/404.md',
  );
});

test('a group Starlight renders with fewer than two pages is refused, naming the group and the page it holds or that it holds none, whatever page is rendered', () => {
  const start = rendered('Start here', [link('/', true), link('/why/')]);
  stopsOn([start, rendered('GraphQL', [link('/graphql/')])], tooFew('GraphQL', '/graphql/'));
  stopsOn([rendered('GraphQL', [link('/graphql/', true)])], tooFew('GraphQL', '/graphql/'), 'graphql', 'src/content/docs/graphql/index.mdx');
  stopsOn([rendered('GraphQL', [link('/graphql/')])], tooFew('GraphQL', '/graphql/'), '404', 'src/content/docs/404.md');
  stopsOn([start, rendered('MCP', [])], tooFewEmpty('MCP'));
  stopsOn([start, rendered('Tutorial', [])], tooFewEmpty('Tutorial'), 'tutorial', 'src/content/docs/tutorial/index.mdx');
  const menu = [start, rendered('Serving clients', [link('/http/'), link('/graphql/')])];
  assert.equal(menuOn(menu, '', 'src/content/docs/index.mdx'), menu);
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
  stopsOn([rendered('A', [link('/x/'), link('/y/')]), rendered('B', [link('/x/'), link('/z/')])], linkedTwice('/x/', 'A', 'B'));
  stopsOn([rendered('A', [rendered('g', [link('/a/g/y/')])])], third('A', 'g', '/a/g/y/'));
  stopsOn([rendered('A', [link('/x/'), link('/x/')]), row('B', '/y/')], linkedTwice('/x/', 'A', 'A'));
  stopsOn([row('B', '/x/'), rendered('A', [link('/x/'), link('/x/')])], rowIsLink('B', '/x/'));
  stopsOn([rendered('A', [link('/x/'), link('/y/')]), row('B', '/x/')], rowIsLink('B', '/x/'));
  stopsOn([rendered('A', [link('/x/')]), rendered('B', [link('/x/'), link('/z/')])], tooFew('A', '/x/'));
  stopsOn([rendered('A', [link('/x/'), link('/y/')]), rendered('B', [link('/x/')])], linkedTwice('/x/', 'A', 'B'));
  stopsOn([rendered('A', [link('/x/')]), row('B', '/y/')], tooFew('A', '/x/'));
  stopsOn([rendered('A', [link('/y/')])], tooFew('A', '/y/'));
  stopsOn([rendered('A', [link('/x/#a'), rendered('g', [link('/a/g/y/')])])], third('A', 'g', '/a/g/y/'));
  stopsOn([rendered('A', [link('/x/'), link('/x/'), link('/y/#a')])], linkedTwice('/x/', 'A', 'A'));
  stopsOn([rendered('A', [link('/x/'), link('/y/#a'), link('/x/')])], notAPage('A', '/y/#a'));
  stopsOn([rendered('A', [link('/x/'), link('https://example.com/'), link('https://example.com/')])], notAPage('A', 'https://example.com/'));
  stopsOn([rendered('A', [link('/x/#a')])], notAPage('A', '/x/#a'));
  stopsOn([rendered('A', [link('/x/')]), rendered('B', [link('/y/#a'), link('/z/')])], tooFew('A', '/x/'));
  stopsOn([rendered('A', [link('/x/'), link('/y/#a')]), row('B', '/z/')], notAPage('A', '/y/#a'));
});
