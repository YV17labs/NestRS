import { defineCollection } from 'astro:content';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';

// `nestrs docs` ships every file of the folder and names a page by its file's
// path, so the site serves a page there or refuses the build
// (.claude/decisions/docs-page-is-its-path.md).
const PAGE = /^(?:[a-z0-9-]+\/)*[a-z0-9-]+\.mdx?$/;

function pageId({ entry, data }: { entry: string; data: Record<string, unknown> }): string {
  if (!PAGE.test(entry)) {
    throw new Error(
      `docs page \`${entry}\` is not served at its path: name each folder and the file in lowercase ASCII letters, digits and \`-\`, ending \`.md\` or \`.mdx\` — \`nestrs docs\` names a page by its file's path`,
    );
  }
  if (data.slug !== undefined) {
    throw new Error(
      `docs page \`${entry}\` sets \`slug\`: a page is served at its file's path, which \`nestrs docs\` names it by — move the file instead`,
    );
  }
  if (data.draft === true) {
    throw new Error(
      `docs page \`${entry}\` sets \`draft: true\`: the nestrs CLI ships every page of this folder, so a page here is published — keep an unfinished page on its branch`,
    );
  }
  return entry.replace(/\.mdx?$/, '').replace(/\/index$/, '');
}

export const collections = {
  docs: defineCollection({ loader: docsLoader({ generateId: pageId }), schema: docsSchema() }),
};
