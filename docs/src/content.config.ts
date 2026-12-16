import { defineCollection } from 'astro:content';
import { docsLoader } from '@astrojs/starlight/loaders';
import { docsSchema } from '@astrojs/starlight/schema';
import { pageIds } from './pages.mjs';
import { TABLES, redirectsIn, tablesIn } from './redirects.mjs';

// No check is written here: Node cannot load `astro:content`, so a refusal in this file has no test (pages.mjs).
export const collections = {
  docs: defineCollection({ loader: docsLoader({ generateId: pageIds(redirectsIn(tablesIn(TABLES))) }), schema: docsSchema() }),
};
