// What `astro build` does with a tree it must refuse. pages.test.mjs and redirects.test.mjs pin each refusal's
// sentence by calling the function; a call dropped from content.config.ts or astro.config.mjs leaves them green,
// so each test here builds a copy of this tree's shell (the config and src/, less its pages) holding pages and a
// redirect table of its own, and reads the sentence off the build.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { pageIds } from './pages.mjs';
import { redirectsIn } from './redirects.mjs';

const DOCS = fileURLToPath(new URL('..', import.meta.url));
const PAGES = join(DOCS, 'src', 'content', 'docs');
const PAGE = '---\ntitle: A page\n---\n\nA page.\n';

/** `astro build` over a copy of this tree's shell holding `pages`, each a path below the pages' folder, and `redirects` as its redirects.json. */
function build(pages, redirects) {
  // Under docs/, never the system's temporary folder: the copy finds `astro` in this tree's node_modules as the
  // tree does, and keeps a cache of its own, where a linked node_modules would hand it the tree's (`.astro`).
  const root = mkdtempSync(join(DOCS, '.build-test-'));
  try {
    for (const file of ['astro.config.mjs', 'tsconfig.json']) cpSync(join(DOCS, file), join(root, file));
    cpSync(join(DOCS, 'src'), join(root, 'src'), {
      recursive: true,
      filter: (from) => from !== PAGES && !from.endsWith('.test.mjs'),
    });
    for (const page of pages) {
      const file = join(root, 'src', 'content', 'docs', page);
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, PAGE);
    }
    writeFileSync(join(root, 'src', 'redirects.json'), JSON.stringify(redirects));
    // One tree alone at `/`, whatever line the caller builds; and a build failed on purpose sends Astro's telemetry nothing.
    const env = { ...process.env, ASTRO_TELEMETRY_DISABLED: '1' };
    for (const name of ['DOCS_LINE', 'DOCS_LINES', 'DOCS_BUILT', 'ASTRO_BASE', 'ASTRO_SITE']) delete env[name];
    return spawnSync(process.execPath, [join(DOCS, 'node_modules', 'astro', 'bin', 'astro.mjs'), 'build'], {
      cwd: root,
      env,
      encoding: 'utf8',
      timeout: 120_000,
    });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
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

function refuses({ status, stderr }, sentence) {
  assert.equal(status, 1, stderr);
  assert.ok(stderr.includes(sentence), stderr);
}

test("a build holding a page at a redirected route is refused, in pageIds' sentence", () => {
  const redirects = { '/old/': '/' };
  const read = { entry: 'old.mdx', base: new URL('file:///nestrs-build/'), data: {} };
  refuses(build(['index.mdx', 'old.mdx'], redirects), sentenceOf(() => pageIds(redirects)(read)));
});

test("a build holding a redirect under a line's name is refused, in redirectsIn's sentence", () => {
  const redirects = { '/main/old/': '/' };
  refuses(build(['index.mdx'], redirects), sentenceOf(() => redirectsIn(redirects)));
});
