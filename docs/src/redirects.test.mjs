import { test } from 'node:test';
import assert from 'node:assert/strict';
import { redirectsIn } from './redirects.mjs';

const refuses = (table, message) => assert.throws(() => redirectsIn(table), { name: 'Error', message });
const misshapen = (from, to) => `src/redirects.json: \`${from}\` to ${JSON.stringify(to)} is not a redirect between two routes of the site, each written \`/like/this/\` in lowercase ASCII letters, digits and \`-\` — \`main\`'s \`nestrs docs\` follows this table offline`;
const underALine = (from, to) => `src/redirects.json: \`${from}\` to \`${to}\` names a route under a line's name, where the site serves that line and \`main\`'s \`nestrs docs\` reads the line's own page — a redirect is written as its own line serves it, with no line's name`;

test('a table of redirects between routes is returned as it is written', () => {
  const table = { '/old/': '/new/', '/a/b/': '/', '/index/': '/a/', '/cli/main/': '/cli/', '/mains/': '/a/main/' };
  assert.equal(redirectsIn(table), table);
  assert.deepEqual(redirectsIn({}), {});
});

test('an entry that is not route to route is refused, its destination printed as JSON', () => {
  for (const from of ['old/', '/old', '/Old/', '/a_b/', '/a//b/', '', '/a/?b/', 'https://nestrs.dev/a/']) {
    refuses({ [from]: '/a/' }, misshapen(from, '/a/'));
  }
  for (const to of ['/new', 'new/', '/New/', 'https://nestrs.dev/a/', '/a/#b', 5, null, ['/a/'], { to: '/a/' }]) {
    refuses({ '/old/': to }, misshapen('/old/', to));
  }
});

test("a route under a line's name is refused on either side", () => {
  refuses({ '/main/old/': '/a/' }, underALine('/main/old/', '/a/'));
  refuses({ '/main/': '/a/' }, underALine('/main/', '/a/'));
  refuses({ '/old/': '/main/' }, underALine('/old/', '/main/'));
  refuses({ '/old/': '/main/a/' }, underALine('/old/', '/main/a/'));
});

test("the route's shape is read before the line's name", () => {
  refuses({ '/7.x/old/': '/a/' }, misshapen('/7.x/old/', '/a/'));
  refuses({ '/old/': '/10.x/' }, misshapen('/old/', '/10.x/'));
  refuses({ '/main/old/': 5 }, misshapen('/main/old/', 5));
  refuses({ '/main/old/': '/New/' }, misshapen('/main/old/', '/New/'));
});

test("the first entry at fault, in the table's order, is the one named", () => {
  refuses({ '/a/': '/b/', '/main/x/': '/b/', '/C/': '/b/' }, underALine('/main/x/', '/b/'));
  refuses({ '/a/': '/b/', '/C/': '/b/', '/main/x/': '/b/' }, misshapen('/C/', '/b/'));
});
