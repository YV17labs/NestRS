// The pages of nestrs.dev, as `main`'s `nestrs docs` names them: one shell builds every line, and that CLI ships every
// file of the pages' folder and names a page by its file's path, so the site serves a page there or refuses the build,
// on this line too (`main`'s .claude/decisions/docs-page-is-its-path.md). content.config.ts hands `pageIds` to Starlight's loader; the refusals
// live here because Node cannot load that file (`astro:content`), and this one imports Node alone.
import { existsSync } from 'node:fs';
import { underLine } from './lines.mjs';
import { tableOf } from './redirects.mjs';

/** A page's file, as its path below the pages' folder: each folder and the name in lowercase ASCII letters, digits and `-`, ending `.md` or `.mdx`. */
export const PAGE = /^(?:[a-z0-9-]+\/)*[a-z0-9-]+\.mdx?$/;

const route = (id) => (id === 'index' ? '/' : `/${id}/`);

/**
 * What `docsLoader` takes as `generateId`, for one build whose redirect table is `redirects` (the tables
 * redirects.mjs joins): a page's id is its file's path without its extension, an `index` its folder's, the root's
 * `index`. It throws on a page the site would not serve there or would leave out of its menu, the first of, in this
 * order: a path outside `PAGE`; a frontmatter `slug`; `draft: true`; `sidebar.hidden: true`; an id under a line's name
 * (`underLine`, lines.mjs); an id the table redirects; an id read from another file still on disk.
 */
export function pageIds(redirects) {
  // The file each id was read from. Astro's own duplicate check reads its store
  // across an await and only warns, so two files loaded together pass it.
  const served = new Map();
  // The key redirecting each page id, as `main`'s `nestrs docs` reads it: `/index/` names the root page. `redirectsIn`
  // (redirects.mjs) holds each key to a route under its section, so none is `/`, at config load.
  const redirected = new Map(Object.keys(redirects).map((from) => [from.slice(1, -1), from]));
  return ({ entry, base, data }) => {
    if (!PAGE.test(entry)) {
      throw new Error(
        `docs page \`${entry}\` is not served at its path: name each folder and the file in lowercase ASCII letters, digits and \`-\`, ending \`.md\` or \`.mdx\` — \`main\`'s \`nestrs docs\` names a page by its file's path`,
      );
    }
    if (data.slug !== undefined) {
      throw new Error(
        `docs page \`${entry}\` sets \`slug\`: a page is served at its file's path, which \`main\`'s \`nestrs docs\` names it by — move the file instead`,
      );
    }
    if (data.draft === true) {
      throw new Error(
        `docs page \`${entry}\` sets \`draft: true\`: \`main\`'s nestrs CLI ships every page of this folder, and one shell builds every line, so a page here is published — keep an unfinished page on its branch`,
      );
    }
    if (data.sidebar?.hidden === true) {
      throw new Error(
        `docs page \`${entry}\` sets \`sidebar.hidden: true\`: every page stands in the menu, where \`menuIn\` (docs/src/menu.mjs) counts it listed (docs/STYLE.md §H) — remove the key`,
      );
    }
    const id = entry.replace(/\.mdx?$/, '').replace(/\/index$/, '');
    if (underLine(id)) {
      throw new Error(
        `docs page \`${entry}\` stands under a line's name: \`${route(id)}\` belongs to that line, which the site serves under its name, and \`main\`'s \`nestrs docs\` reads a link there as the line's own page — name its first folder or file otherwise`,
      );
    }
    const from = redirected.get(id);
    if (from !== undefined) {
      throw new Error(
        `docs page \`${entry}\` is served at \`${route(id)}\`, and \`${tableOf(from)}\` redirects \`${from}\`, which \`main\`'s \`nestrs docs\` reads as that page: a route is a page or a redirect — remove the entry or move the page`,
      );
    }
    const other = served.get(id);
    // Under `astro dev` a renamed file leaves its old path here: only a file still on disk conflicts.
    if (other !== undefined && other !== entry && existsSync(new URL(other, base))) {
      throw new Error(
        `docs pages \`${other}\` and \`${entry}\` are both served at \`${route(id)}\`: keep one — \`main\`'s \`nestrs docs\` names a page by its file's path, and one path names one page`,
      );
    }
    served.set(id, entry);
    return id;
  };
}
