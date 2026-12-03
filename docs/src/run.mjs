// What one run of the Docs workflow builds (.github/workflows/docs.yml), read
// off the remote's release branches: every documented line, the latest release,
// the line this checkout is built as, and whether the run deploys.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { lineOf } from './lines.mjs';

/**
 * `heads` is the output of `git ls-remote --heads`, `branch` the run's branch (a
 * pull request's base). A branch that is no line's is skipped.
 */
export function runOf({ heads, branch, event }) {
  const released = heads
    .split('\n')
    .map((head) => lineOf(head.split('refs/heads/')[1] ?? ''))
    .filter((line) => line && line !== 'main')
    .sort((a, b) => parseInt(a, 10) - parseInt(b, 10));
  return {
    lines: [...released, 'main'].join(' '),
    latest: released.at(-1) ?? '',
    own: lineOf(branch) ?? 'main',
    deploys: event !== 'pull_request' && lineOf(branch) !== undefined,
  };
}

// Run by the workflow: the heads on stdin, one `key=value` per output.
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { BRANCH = '', EVENT = '' } = process.env;
  const run = runOf({ heads: readFileSync(0, 'utf8'), branch: BRANCH, event: EVENT });
  for (const [key, value] of Object.entries(run)) console.log(`${key}=${value}`);
}
