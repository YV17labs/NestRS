// The permalinks of nestrs.dev (.claude/decisions/docs-line-per-branch.md, Permalinks). The latest release is served
// at the bare URL, so what it serves a reader or an agent answers under its line's name too: each route as a redirect
// to the bare one, each file of its llms.txt family as the same file. A link written `/7.x/page/` reaches 7.x's page
// while 7.x is the latest and once a newer major is.
import { copyFileSync, mkdirSync, readdirSync } from 'node:fs';
import { dirname, join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

// A page's file, as `pageId` holds it (content.config.ts): each folder and the name in lowercase ASCII letters, digits
// and `-`. Starlight's loader reads no file named `_…`, a partial, and `pageId` stops the build on any other name: a
// file outside this grammar is served nowhere.
const PAGE = /^(?:[a-z0-9-]+\/)*[a-z0-9-]+\.mdx?$/;
const EXTENSION = /\.mdx?$/;

/** Every file under `dir`, each as its path below it, `/`-separated. */
const filesIn = (dir) => readdirSync(dir, { recursive: true }).map((file) => file.split(sep).join('/'));

// What `starlight-llms-txt` writes for an agent, as a path in a build: `llms.txt`, a documentation set beside it
// (`llms-full.txt`), a custom set (`_llms-txt/<set>.txt`).
const LLMS = /^(?:llms(?:-[^/]+)?\.txt|_llms-txt\/[^/]+\.txt)$/;

/**
 * The route of each page under `content`, the folder a tree's pages are read from, sorted: a page is served at its
 * file's path, an `index` at its folder's (`pageId`, content.config.ts). A file that is no page (`PAGE`) has no route,
 * nor has the error page, `404`.
 */
export function routesIn(content) {
  return filesIn(content)
    .filter((file) => PAGE.test(file))
    .map((file) => file.replace(EXTENSION, '').replace(/(^|\/)index$/, ''))
    .filter((id) => id !== '404')
    .map((id) => (id === '' ? '/' : `/${id}/`))
    .sort();
}

/**
 * The latest release's permalinks, as redirects: each route it serves, a page's (`routes`) or a moved one's
 * (`redirects`, redirects.json), under the line's name, to where the bare URL serves it. None for any other line,
 * which is served under its name, nor for a build of one tree, which has no name.
 */
export function permalinksOf(lines, routes, redirects) {
  if (!lines || lines.line !== lines.latest) return {};
  const under = (route) => `/${lines.line}${route}`;
  return Object.fromEntries([
    ...routes.map((route) => [under(route), route]),
    ...Object.entries(redirects).map(([from, to]) => [under(from), to]),
  ]);
}

/**
 * The permalinks a build did not write, `files` every file it wrote: an `index.html` outside the line's folder with
 * none at the same path inside it, named by the missing file, sorted. None for any build but the latest release's.
 */
export function unlinkedOf(lines, files) {
  if (!lines || lines.line !== lines.latest) return [];
  const own = `${lines.line}/`;
  const written = new Set(files);
  return files
    .filter((file) => /(^|\/)index\.html$/.test(file) && !file.startsWith(own))
    .map((file) => own + file)
    .filter((file) => !written.has(file))
    .sort();
}

/** Astro integration: the latest release's build stops on a route it serves with no permalink (`unlinkedOf`). */
export function permalinkOnEveryRoute(lines) {
  return {
    name: 'nestrs-permalink-on-every-route',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const unlinked = unlinkedOf(lines, filesIn(fileURLToPath(dir)));
        if (unlinked.length > 0) {
          throw new Error(
            `${unlinked.length} route(s) of line \`${lines.line}\`, the latest release, have no permalink (docs/src/permalinks.mjs, \`unlinkedOf\`): the build wrote none of the files below. \`routesIn\` reads a page's route off its file under src/content/docs, and astro.config.mjs passes \`permalinksOf\` every route the site serves.\n${unlinked.join('\n')}`,
          );
        }
      },
    },
  };
}

/**
 * The llms.txt family the latest release's build wrote, `files` every file it wrote, sorted: a static host redirects
 * no `.txt`, so each is served under the line's name too, as the same file. None for any build but the latest
 * release's.
 */
export function llmsFilesOf(lines, files) {
  if (!lines || lines.line !== lines.latest) return [];
  return files.filter((file) => LLMS.test(file)).sort();
}

/** Astro integration: the latest release's build writes each file of its llms.txt family under its line's name too (`llmsFilesOf`). */
export function permalinkOnEveryLlmsFile(lines) {
  return {
    name: 'nestrs-permalink-on-every-llms-file',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const root = fileURLToPath(dir);
        for (const file of llmsFilesOf(lines, filesIn(root))) {
          const copy = join(root, lines.line, file);
          mkdirSync(dirname(copy), { recursive: true });
          copyFileSync(join(root, file), copy);
        }
      },
    },
  };
}
