import { withBase } from './base.mjs';

// The sentence a page ships when it declares no `description` of its own.
//
// Read by the Astro config (the site-wide `<meta name="description">`) and by
// the route middleware (the per-page Twitter card). Two renderings of one
// claim, not two claims — so a change to it is one edit, and the two cannot
// answer differently for the same page.
export const DEFAULT_DESCRIPTION =
  'The Rust framework for modular, scalable backends — you write the business logic, it carries the rest.';

/** What `llms.txt` tells an agent before the documentation sets; the page it names is this build's own. */
export const llmsDetails = (base) =>
  `NestRS sits on top of hyper/tokio. It is decorator-driven (procedural macros: #[module], #[controller], #[resolver], #[gateway], #[processor], #[scheduled], #[mcp]), with a flat type-id DI container verified at boot (the "access graph"), an ambient data context that installs a request-scoped executor and ability, row-level filtering and response masking via ability-based authorization, and per-binary subsets through module-gated discovery. NestRS is opinionated about layout and naming, and #[module] carries no "controllers" list, so a type's name is the only thing that says what it is for: read ${withBase(base, '/architecture/')} first and follow it when writing or reviewing NestRS code. A generated project commits the same rules as AGENTS.md at its root.`;

/** The absolute URL of the social card `og:image` and `twitter:image` name: this build's own file. */
export const socialImage = (base, site) => new URL(withBase(base, '/social-preview.png'), site).href;

/**
 * The JSON-LD the site's one home ships, naming the home this build serves.
 *
 * The origin is the build's, never a literal: `ASTRO_SITE` exists so a preview
 * or a fork deploy serves a different one, and a JSON-LD `@id` is an identity
 * key, so a preview claiming to be nestrs.dev publishes data about a site it is not.
 */
export function structuredData(base, site) {
  const home = new URL(withBase(base, '/'), site).href;
  return {
    '@context': 'https://schema.org',
    '@graph': [
      {
        '@type': 'WebSite',
        '@id': `${home}#website`,
        url: home,
        name: 'NestRS',
        description: DEFAULT_DESCRIPTION,
        inLanguage: 'en',
      },
      {
        '@type': 'SoftwareApplication',
        name: 'NestRS',
        applicationCategory: 'DeveloperApplication',
        operatingSystem: 'Cross-platform',
        description: DEFAULT_DESCRIPTION,
        url: home,
        offers: { '@type': 'Offer', price: '0', priceCurrency: 'USD' },
      },
    ],
  };
}
