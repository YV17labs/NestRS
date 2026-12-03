import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { attributeOf, elementsOf, withBase, writtenIn } from './base.mjs';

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
  `NestRS sits on top of hyper/tokio. It is decorator-driven (procedural macros: #[module], #[controller], #[resolver], #[gateway], #[processor], #[scheduled], #[mcp]), with a flat type-id DI container verified at boot (the "access graph"), an ambient data context that installs a request-scoped executor and ability, row-level filtering and response masking via ability-based authorization, and per-binary subsets through module-gated discovery. NestRS is opinionated about layout and naming, and #[module] carries no "controllers" list, so a type's name is the only thing that says what it is for: read ${withBase(base, '/architecture/')} first and follow it when writing or reviewing NestRS code. A generated project commits the same rules as AGENTS.md at its root. These pages document one release line: an app reads its own release's with \`nestrs docs\`, which the nestrs CLI ships offline.`;

/** The URL of the home a build serves under `base` on `site`. */
const homeOf = (base, site) => new URL(withBase(base, '/'), site).href;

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
  const home = homeOf(base, site);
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

/** The `content` of the first `<meta>` whose `key` attribute is `name`. */
function metaOf(elements, key, name) {
  const meta = elements.find((element) => element.tagName === 'meta' && attributeOf(element, key) === name);
  return meta && attributeOf(meta, 'content');
}

/**
 * What the home a build wrote gets wrong in naming that build, `home` its URL: `og:image` names a file the build
 * wrote under `home` (`written`, `writtenIn`), `twitter:image` the same URL, and the JSON-LD, where the home ships it,
 * names `home` in each `url` and under it in each `@id`. Neither a `<meta>`'s `content` nor a script's body is read by
 * `straysOf`, so this is what holds the social image and the JSON-LD on a built page.
 */
export function homeFaultsOf(home, page, written) {
  const elements = elementsOf(page);
  const image = metaOf(elements, 'property', 'og:image');
  if (image === undefined) return ['the home names no og:image'];
  const faults = [];
  const path = image.startsWith(home) ? image.slice(home.length) : '';
  if (path === '') faults.push(`og:image, ${image}, is not under ${home}, this build's own URL`);
  else if (!written(path)) faults.push(`og:image names ${path}, a file this build did not write`);
  const twitter = metaOf(elements, 'name', 'twitter:image');
  if (twitter !== image) faults.push(`twitter:image, ${twitter}, is not its og:image`);
  return [...faults, ...elements.filter(isJsonLd).flatMap((script) => dataFaultsOf(home, script))];
}

const isJsonLd = (element) => element.tagName === 'script' && attributeOf(element, 'type') === 'application/ld+json';

/** What a JSON-LD script gets wrong in naming `home`: each node's `url` is `home`, its `@id` a fragment of it. */
function dataFaultsOf(home, script) {
  let data;
  try {
    data = JSON.parse(script.childNodes.map((node) => node.value).join(''));
  } catch {
    return ['the JSON-LD does not parse'];
  }
  const faults = [];
  for (const node of data['@graph'] ?? [data]) {
    const id = node['@id'];
    if (id !== undefined && !id.startsWith(`${home}#`)) faults.push(`the JSON-LD's ${node['@type']} @id, ${id}, is not under ${home}, this build's home`);
    if (node.url !== undefined && node.url !== home) faults.push(`the JSON-LD's ${node['@type']} url, ${node.url}, is not ${home}, this build's home`);
  }
  return faults;
}

/** Astro integration: every build, of one tree or of a line, stops on a home that does not name its own build (`homeFaultsOf`). */
export function homeOfItsBuild(base, site) {
  const home = homeOf(base, site);
  return {
    name: 'nestrs-home-of-its-build',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const root = fileURLToPath(dir);
        const faults = homeFaultsOf(home, readFileSync(join(root, 'index.html'), 'utf8'), writtenIn(root));
        if (faults.length > 0) {
          throw new Error(`${faults.length} fault(s) in how the home names its own build, ${home} (docs/src/brand.mjs, \`homeFaultsOf\`):\n${faults.join('\n')}`);
        }
      },
    },
  };
}
