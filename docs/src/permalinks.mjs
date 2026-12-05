// The permalinks of nestrs.dev (.claude/decisions/docs-line-per-branch.md, Permalinks). The latest release is served
// at the bare URL, so each route it serves answers under its line's name too, as a redirect to the bare one: a link
// written `/7.x/page/` reaches 7.x's page while 7.x is the latest and once a newer major is.
import { readdirSync } from 'node:fs';
import { sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const PAGE = /\.mdx?$/;

/** Every file under `dir`, each as its path below it, `/`-separated. */
const filesIn = (dir) => readdirSync(dir, { recursive: true }).map((file) => file.split(sep).join('/'));

/**
 * The route of each page under `content`, the folder a tree's pages are read from, sorted: a page is served at its
 * file's path, an `index` at its folder's (`pageId`, content.config.ts). The error page, `404`, has no route.
 */
export function routesIn(content) {
  return filesIn(content)
    .filter((file) => PAGE.test(file))
    .map((file) => file.replace(PAGE, '').replace(/(^|\/)index$/, ''))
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
