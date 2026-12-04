import { existsSync } from 'node:fs';
import { defineCollection } from 'astro:content';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';
import { underLine } from './lines.mjs';
import REDIRECTS from './redirects.json';

// One shell builds every line, and `main`'s `nestrs docs` ships every file of
// the folder and names a page by its file's path, so the site serves a page
// there or refuses the build, on this line too (`main`'s
// .claude/decisions/docs-page-is-its-path.md).
const PAGE = /^(?:[a-z0-9-]+\/)*[a-z0-9-]+\.mdx?$/;

// The file each id was read from. Astro's own duplicate check reads its store
// across an await and only warns, so two files loaded together pass it.
const served = new Map<string, string>();

// The key redirecting each page id, as `main`'s `nestrs docs` reads it:
// `/index/` names the root page. astro.config.mjs holds each key to
// `/like/this/`.
const redirected = new Map(
  Object.keys(REDIRECTS).map((from): [string, string] => [from.slice(1, -1) || 'index', from]),
);

const route = (id: string) => (id === 'index' ? '/' : `/${id}/`);

function pageId({
  entry,
  base,
  data,
}: {
  entry: string;
  base: URL;
  data: Record<string, unknown>;
}): string {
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
  const id = entry.replace(/\.mdx?$/, '').replace(/\/index$/, '');
  if (underLine(id)) {
    throw new Error(
      `docs page \`${entry}\` stands under a line's name: the site serves that line at \`${route(id)}\`, and \`main\`'s \`nestrs docs\` reads a link there as the line's own page — name its first folder or file otherwise`,
    );
  }
  const from = redirected.get(id);
  if (from !== undefined) {
    throw new Error(
      `docs page \`${entry}\` is served at \`${route(id)}\`, and \`src/redirects.json\` redirects \`${from}\`, which \`main\`'s \`nestrs docs\` reads as that page: a route is a page or a redirect — remove the entry or move the page`,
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
}

export const collections = {
  docs: defineCollection({ loader: docsLoader({ generateId: pageId }), schema: docsSchema() }),
};
