import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { runOf } from './run.mjs';

const heads =
  'a\trefs/heads/release/7.x\nb\trefs/heads/release/10.x\nc\trefs/heads/release/9.x\nd\trefs/heads/release/07.x\ne\trefs/heads/release/next.x\n';

test('the lines are the release branches the grammar holds, oldest first, then main', () => {
  const run = runOf({ heads, branch: 'main', event: 'push' });
  assert.equal(run.lines, '7.x 9.x 10.x main');
  assert.equal(run.latest, '10.x');
  for (const none of ['d\trefs/heads/release/07.x\n', '']) {
    const alone = runOf({ heads: none, branch: 'main', event: 'push' });
    assert.equal(alone.lines, 'main');
    assert.equal(alone.latest, '');
  }
});

test("the checkout is its branch's line, or main", () => {
  assert.equal(runOf({ heads, branch: 'release/7.x', event: 'push' }).own, '7.x');
  for (const branch of ['main', 'feat/x', 'release/07.x', 'refs/tags/v7.0.0']) {
    assert.equal(runOf({ heads, branch, event: 'push' }).own, 'main', branch);
  }
});

test("a run deploys from a line's branch, never as a pull request", () => {
  for (const [branch, event] of [
    ['main', 'push'],
    ['release/7.x', 'workflow_dispatch'],
  ]) {
    assert.equal(runOf({ heads, branch, event }).deploys, true, `${branch} ${event}`);
  }
  for (const [branch, event] of [
    ['release/7.x', 'pull_request'],
    ['feat/x', 'workflow_dispatch'],
    ['release/07.x', 'push'],
  ]) {
    assert.equal(runOf({ heads, branch, event }).deploys, false, `${branch} ${event}`);
  }
});

test('the workflow reads one key=value per output', () => {
  const { stdout } = spawnSync(process.execPath, [fileURLToPath(new URL('./run.mjs', import.meta.url))], {
    input: 'a\trefs/heads/release/7.x\n',
    env: { ...process.env, BRANCH: 'main', EVENT: 'push' },
    encoding: 'utf8',
  });
  assert.equal(stdout, 'lines=7.x main\nlatest=7.x\nown=main\ndeploys=true\n');
});
