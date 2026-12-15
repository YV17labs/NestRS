import { defineRouteMiddleware } from '@astrojs/starlight/route-data';

import { DEFAULT_DESCRIPTION as defaultDescription, structuredData } from './brand.mjs';
import { paginationUnder } from './base.mjs';
import { BUILT, LINES, bannerOf, canonicalOf, canonicalize, isSiteHome } from './lines.mjs';
import { menuOn } from './menu.mjs';

/** Each page's place in the menu (`menuOn`, menu.mjs); per-page Twitter tags, a frontmatter `prev`/`next` link under the base, a line's banner and canonical link; JSON-LD on the site's one home. */
export const onRequest = defineRouteMiddleware((context) => {
  const { head, entry, id, pagination, sidebar } = context.locals.starlightRoute;
  menuOn(sidebar, id, entry.filePath);
  paginationUnder(import.meta.env.BASE_URL, pagination, entry.data);
  if (LINES) {
    const banner = bannerOf(LINES, id, BUILT);
    if (banner) entry.data.banner = { content: banner };
    const canonical = canonicalOf(LINES, id, BUILT);
    if (canonical && context.site) canonicalize(head, new URL(canonical, context.site).href);
  }
  const title = entry.data.title;
  const description = entry.data.description ?? defaultDescription;

  head.push(
    { tag: 'meta', attrs: { name: 'twitter:title', content: title } },
    { tag: 'meta', attrs: { name: 'twitter:description', content: description } }
  );

  if (!isSiteHome(LINES, id)) return;

  head.push({
    tag: 'script',
    attrs: { type: 'application/ld+json' },
    content: JSON.stringify(structuredData(import.meta.env.BASE_URL, context.site)),
  });
});
