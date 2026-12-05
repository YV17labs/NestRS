import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { runOf } from './run.mjs';

const heads =
  'a\trefs/heads/release/7.x\nb\trefs/heads/release/10.x\nc\trefs/heads/release/9.x\nd\trefs/heads/release/07.x\ne\trefs/heads/release/next.x\n';

test('the lines are the release branches the grammar holds, oldest first, then main', () => {
  const run = runOf({ heads, branch: 'main', group: 'docs-site' });
  assert.equal(run.lines, '7.x 9.x 10.x main');
  assert.equal(run.latest, '10.x');
  for (const none of ['d\trefs/heads/release/07.x\n', '']) {
    const alone = runOf({ heads: none, branch: 'main', group: 'docs-site' });
    assert.equal(alone.lines, 'main');
    assert.equal(alone.latest, '');
  }
});

test("the checkout is its branch's line, or main", () => {
  assert.equal(runOf({ heads, branch: 'release/7.x', group: 'docs-site' }).own, '7.x');
  for (const [branch, group] of [
    ['main', 'docs-site'],
    ['feat/x', 'docs-refs/heads/feat/x'],
    ['release/07.x', 'docs-refs/pull/3/merge'],
    ['refs/tags/v7.0.0', 'docs-refs/tags/v7.0.0'],
  ]) {
    assert.equal(runOf({ heads, branch, group }).own, 'main', branch);
  }
});

test("the checkout's line is a line before the remote's branch holds the shell", () => {
  for (const [remote, lines, latest] of [
    ['', '7.x main', '7.x'],
    ['b\trefs/heads/release/10.x\n', '7.x 10.x main', '10.x'],
    ['a\trefs/heads/release/7.x\n', '7.x main', '7.x'],
  ]) {
    const run = runOf({ heads: remote, branch: 'release/7.x', group: 'docs-refs/pull/3/merge' });
    assert.equal(run.lines, lines, remote);
    assert.equal(run.latest, latest, remote);
    assert.equal(run.own, '7.x', remote);
  }
  assert.equal(runOf({ heads: '', branch: 'release/7.x', group: 'docs-refs/pull/3/merge' }).rehearsal, '/7.x/');
});

test('a run deploys exactly when it is in the deploying group', () => {
  const cases = [
    ['main', 'docs-site', true, 'main'],
    ['release/7.x', 'docs-refs/pull/3/merge', false, '7.x'],
    ['feat/x', 'docs-refs/heads/feat/x', false, 'main'],
    ['release/next.x', 'docs-site', true, ''],
  ];
  for (const [branch, group, deploys, own] of cases) {
    const run = runOf({ heads, branch, group });
    assert.equal(run.deploys, deploys, `${branch} ${group}`);
    assert.equal(run.own, own, `${branch} ${group}`);
  }
  assert.equal(runOf({ heads, branch: 'release/07.x', group: 'docs-refs/pull/4/merge' }).own, 'main');
});

test("the tree under test is rehearsed at the path it is not served at yet", () => {
  const one = 'a\trefs/heads/release/7.x\n';
  for (const [remote, branch, group, rehearsal] of [
    ['', 'main', 'docs-refs/pull/3/merge', '/main/'],
    ['', 'feat/x', 'docs-refs/heads/feat/x', '/main/'],
    [one, 'release/7.x', 'docs-refs/pull/3/merge', '/7.x/'],
    [one, 'release/7.x', 'docs-site', '/7.x/'],
    [one, 'main', 'docs-site', '/'],
    [one, 'feat/x', 'docs-refs/heads/feat/x', '/'],
    [heads, 'main', 'docs-refs/pull/3/merge', '/'],
    [heads, 'release/7.x', 'docs-site', ''],
    [one, 'release/next.x', 'docs-site', ''],
  ]) {
    assert.equal(runOf({ heads: remote, branch, group }).rehearsal, rehearsal, `${branch} ${group}`);
  }
});

test('the workflow reads one key=value per output', () => {
  const { stdout } = spawnSync(process.execPath, [fileURLToPath(new URL('./run.mjs', import.meta.url))], {
    input: 'a\trefs/heads/release/7.x\n',
    env: { ...process.env, BRANCH: 'main', GROUP: 'docs-site' },
    encoding: 'utf8',
  });
  assert.equal(stdout, 'lines=7.x main\nlatest=7.x\nown=main\ndeploys=true\nrehearsal=/\n');
});
