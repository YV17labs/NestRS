// What one run of the Docs workflow builds (.github/workflows/docs.yml), read
// off the remote's release branches holding this file: every documented line, the latest release,
// the line this checkout is built as, whether the run deploys, and the path
// its own tree is rehearsed under.
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { lineOf } from './lines.mjs';

/** The group docs.yml queues every deploying run in. */
const DEPLOYING = 'docs-site';

function rehearsalOf(own, latest) {
  if (own === '') return '';
  if (latest === '' || own === latest) return `/${own}/`;
  return own === 'main' ? '/' : '';
}

/**
 * `heads` is the output of `git ls-remote --heads`, less each release branch
 * whose head does not hold the site's shell (one cut from a release older than
 * the shell is patched, never documented), `branch` the run's branch (a pull
 * request's base). A branch that is no line's is skipped. The checkout's own
 * line is a line whatever `heads` says: the run reading this file is the shell.
 * `group` is the run's concurrency group. `own` is the line the checkout is built as: its
 * branch's, `main` for any other branch under test, and none for a deploying
 * run from a branch that is no line's, which builds every line from its
 * branch's head.
 * `rehearsal` is the path the checkout is built at one more time, the one it is
 * not served at yet and takes later. `/<own>/` while its line is served at `/`,
 * as a build of one tree: where a URL that does not follow the base first shows.
 * `/` while it is `main`'s beside a latest release, as that release: the one
 * build that writes permalinks (permalinks.mjs). Empty for an older line, which
 * keeps its path, and for a run with no tree of its own.
 */
export function runOf({ heads, branch, group }) {
  const deploys = group === DEPLOYING;
  const own = lineOf(branch) ?? (deploys ? '' : 'main');
  const held = heads.split('\n').map((head) => lineOf(head.split('refs/heads/')[1] ?? ''));
  const released = [...new Set([...held, own])]
    .filter((line) => line && line !== 'main')
    .sort((a, b) => parseInt(a, 10) - parseInt(b, 10));
  const latest = released.at(-1) ?? '';
  return {
    lines: [...released, 'main'].join(' '),
    latest,
    own,
    deploys,
    rehearsal: rehearsalOf(own, latest),
  };
}

// Run by the workflow: the heads on stdin, one `key=value` per output.
if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { BRANCH = '', GROUP = '' } = process.env;
  const run = runOf({ heads: readFileSync(0, 'utf8'), branch: BRANCH, group: GROUP });
  for (const [key, value] of Object.entries(run)) console.log(`${key}=${value}`);
}
