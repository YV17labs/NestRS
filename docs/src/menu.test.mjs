import { test } from 'node:test';
import assert from 'node:assert/strict';
import { menuIn } from './menu.mjs';

const group = (label, items = [{ autogenerate: { directory: label.toLowerCase() } }]) => ({ label, items });
const groups = (count) => Array.from({ length: count }, (_, n) => group(`G${n + 1}`));
const refuses = (menu, message) => assert.throws(() => menuIn(menu), { name: 'Error', message });
const notAGroup = (n) => `the menu's entry ${n} is not a group: every row of the menu is \`{ label, items }\`, a section and its pages (docs/STYLE.md §H)`;
const twice = (label) => `the menu holds two groups labelled \`${label}\`: a group is one row`;
const nested = (label, inner) => `the menu's group \`${label}\` holds a group, \`${inner}\`: the menu is two levels, a group and its pages (docs/STYLE.md §H)`;
const tooMany = (count) => `the menu holds ${count} groups, and at most 12: a page joins the group of what its reader does, never a group of its own (docs/STYLE.md §H)`;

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
  const menu = [{ label: 'A', items: [{ autogenerate: { directory: 'a' } }, { label: 'B', slug: 'b' }] }];
  assert.equal(menuIn(menu), menu);
});

test("the first fault in the menu's order is the one named, a walk fault ahead of the count", () => {
  refuses([group('A'), 'a', group('A')], notAGroup(2));
  refuses([group('A'), group('A'), 'a'], twice('A'));
  const menu = groups(13);
  menu[1] = group('G2', [{ label: 'Inner', items: [] }]);
  refuses(menu, nested('G2', 'Inner'));
});
