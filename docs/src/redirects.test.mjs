import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { redirectsIn, tablesIn } from './redirects.mjs';

const refuses = (tables, message) => assert.throws(() => redirectsIn(tables), { name: 'Error', message });
const misshapen = (section, from, to) => `src/redirects/${section}.json: \`${from}\` to ${JSON.stringify(to)} is not a redirect between two routes of the site, each written \`/like/this/\` in lowercase ASCII letters, digits and \`-\` — \`main\`'s \`nestrs docs\` follows these tables offline`;
const underALine = (section, from, to) => `src/redirects/${section}.json: \`${from}\` to \`${to}\` names a route under a line's name, where the site serves that line and \`main\`'s \`nestrs docs\` reads the line's own page — a redirect is written as its own line serves it, with no line's name`;
const outsideItsSection = (section, from) => `src/redirects/${section}.json: \`${from}\` is not a route under \`/${section}/\` — a redirect is written in the table named for its old route's first segment, so two sections never meet in one file`;
const notAnObject = (section) => `src/redirects/${section}.json: not an object of redirects, each \`"/old/route/": "/live/route/"\``;
const misnamed = (name) => `src/redirects/${name}: a redirect table is named \`<section>.json\`, the first segment of the routes it moves, in lowercase ASCII letters, digits and \`-\``;
const toARedirect = (section, from, to, next, other) => `src/redirects/${section}.json: \`${from}\` to \`${to}\` leads to a redirect, \`${to}\` to \`${next}\` in \`src/redirects/${other}.json\`: a redirect leads to a page, in one hop — write the route that page is served at now`;

/** `use(dir)` over a temporary folder holding `files`, name to text, removed once `use` ends. */
function overFolder(files, use) {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-redirects-'));
  try {
    for (const [name, text] of Object.entries(files)) writeFileSync(join(dir, name), text);
    return use(dir);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test('the tables of a folder are read by section, sorted, and a folder that does not exist holds none', () => {
  overFolder(
    {
      'b.json': '{"/b/": "/a/"}',
      'a.json': '{"/a/x/": "/a/"}',
      '.DS_Store': 'not JSON',
      '.queue.json': '{"/b/": "/c/"}',
      '._a.json': 'not JSON',
    },
    (dir) => {
      const tables = tablesIn(dir);
      assert.deepEqual(Object.keys(tables), ['a', 'b']);
      assert.deepEqual(tables, { a: { '/a/x/': '/a/' }, b: { '/b/': '/a/' } });
      assert.deepEqual(tablesIn(join(dir, 'absent')), {});
    },
  );
});

test('sections sort by their names, never their files', () => {
  overFolder({ 'redis-queue.json': '{}', 'redis.json': '{}' }, (dir) =>
    assert.deepEqual(Object.keys(tablesIn(dir)), ['redis', 'redis-queue']),
  );
});

test('a file that is not `<section>.json` is refused by its name', () => {
  for (const name of ['Queue.json', 'a_b.json', 'a.txt']) {
    overFolder({ 'a.json': '{}', [name]: '{}' }, (dir) =>
      assert.throws(() => tablesIn(dir), { name: 'Error', message: misnamed(name) }),
    );
  }
});

test("a folder inside the tables' folder is refused by its name, and one led by a dot is skipped", () => {
  overFolder({ 'a.json': '{}' }, (dir) => {
    mkdirSync(join(dir, '.parked'));
    writeFileSync(join(dir, '.parked', 'b.json'), '{"/b/": "/a/"}');
    assert.deepEqual(tablesIn(dir), { a: {} });
    mkdirSync(join(dir, 'drivers'));
    assert.throws(() => tablesIn(dir), { name: 'Error', message: misnamed('drivers') });
  });
});

test('a table that does not parse is refused by its file', () => {
  overFolder({ 'a.json': '{"/a/": ' }, (dir) =>
    assert.throws(() => tablesIn(dir), (error) => {
      assert.ok(error.message.startsWith('src/redirects/a.json: does not parse as JSON — '), error.message);
      return true;
    }),
  );
});

test('tables join into one table, sections in order', () => {
  const queue = { '/queue/a/': '/queue/' };
  const throttler = { '/throttler/': '/rate-limiting/' };
  const joined = redirectsIn({ queue, throttler });
  assert.deepEqual(joined, { '/queue/a/': '/queue/', '/throttler/': '/rate-limiting/' });
  assert.deepEqual(Object.keys(joined), ['/queue/a/', '/throttler/']);
  assert.notEqual(joined, queue);
  assert.notEqual(joined, throttler);
  assert.deepEqual(redirectsIn({}), {});
  assert.deepEqual(redirectsIn({ index: { '/index/': '/a/' } }), { '/index/': '/a/' });
});

test('an entry that is not route to route is refused, its destination printed as JSON', () => {
  for (const from of ['old/', '/old', '/Old/', '/a_b/', '/a//b/', '', '/a/?b/', 'https://nestrs.dev/a/']) {
    refuses({ old: { [from]: '/a/' } }, misshapen('old', from, '/a/'));
  }
  for (const to of ['/new', 'new/', '/New/', 'https://nestrs.dev/a/', '/a/#b', 5, null, ['/a/'], { to: '/a/' }]) {
    refuses({ old: { '/old/': to } }, misshapen('old', '/old/', to));
  }
});

test("a route under a line's name is refused on either side", () => {
  refuses({ main: { '/main/old/': '/a/' } }, underALine('main', '/main/old/', '/a/'));
  refuses({ main: { '/main/': '/a/' } }, underALine('main', '/main/', '/a/'));
  refuses({ old: { '/old/': '/main/' } }, underALine('old', '/old/', '/main/'));
  refuses({ old: { '/old/': '/main/a/' } }, underALine('old', '/old/', '/main/a/'));
});

test("the route's shape is read before the line's name", () => {
  refuses({ old: { '/7.x/old/': '/a/' } }, misshapen('old', '/7.x/old/', '/a/'));
  refuses({ old: { '/old/': '/10.x/' } }, misshapen('old', '/old/', '/10.x/'));
  refuses({ main: { '/main/old/': 5 } }, misshapen('main', '/main/old/', 5));
  refuses({ main: { '/main/old/': '/New/' } }, misshapen('main', '/main/old/', '/New/'));
});

test("an entry outside its table's section is refused, the home included", () => {
  refuses({ queue: { '/throttler/': '/a/' } }, outsideItsSection('queue', '/throttler/'));
  refuses({ queue: { '/queues/x/': '/a/' } }, outsideItsSection('queue', '/queues/x/'));
  refuses({ index: { '/': '/a/' } }, outsideItsSection('index', '/'));
});

test('a redirect leading to a redirect is refused, naming both tables: itself, a loop across two tables, a chain', () => {
  refuses({ queue: { '/queue/x/': '/queue/x/' } }, toARedirect('queue', '/queue/x/', '/queue/x/', '/queue/x/', 'queue'));
  refuses(
    { database: { '/database/b/': '/graphql/a/' }, graphql: { '/graphql/a/': '/database/b/' } },
    toARedirect('database', '/database/b/', '/graphql/a/', '/database/b/', 'graphql'),
  );
  refuses({ a: { '/a/x/': '/b/' }, b: { '/b/': '/c/' } }, toARedirect('a', '/a/x/', '/b/', '/c/', 'b'));
  refuses({ a: { '/a/': '/c/' }, b: { '/b/x/': '/a/' } }, toARedirect('b', '/b/x/', '/a/', '/c/', 'a'));
  refuses({ a: { '/a/x/': '/a/y/', '/a/y/': '/b/' } }, toARedirect('a', '/a/x/', '/a/y/', '/b/', 'a'));
  const queue = { '/queue/a/': '/queue/', '/queue/b/': '/queue/' };
  assert.deepEqual(redirectsIn({ queue }), queue);
});

test('a table that is not an object is refused', () => {
  for (const table of [null, [], 'x', 5]) refuses({ a: table }, notAnObject('a'));
});

test("the first entry at fault, in the sections' order then the table's, is the one named", () => {
  refuses({ a: { '/a/': '/b/', '/a/C/': '/b/', '/b/': '/b/' } }, misshapen('a', '/a/C/', '/b/'));
  refuses({ a: { '/a/': '/b/', '/b/': '/b/', '/a/C/': '/b/' } }, outsideItsSection('a', '/b/'));
  refuses({ a: { '/a/': '/main/' }, b: null }, underALine('a', '/a/', '/main/'));
  refuses({ a: { '/a/': '/b/' }, b: null, c: { '/C/': '/b/' } }, notAnObject('b'));
  refuses({ a: { '/a/': '/b/' }, b: { '/b/': '/c/', '/B/': '/c/' } }, misshapen('b', '/B/', '/c/'));
  refuses({ a: { '/a/x/': '/b/', '/a/y/': '/b/' }, b: { '/b/': '/c/' } }, toARedirect('a', '/a/x/', '/b/', '/c/', 'b'));
});
