// Astro puts `base` on its own routes and assets and leaves every URL an author
// writes alone: a line served under `/main/` would send each `/page/` link to
// the latest release's page. This file is where the site adds it.

import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

/** `href` under `base` when it is root-absolute, as written otherwise. */
export function withBase(base, href) {
  if (typeof href !== 'string' || !href.startsWith('/') || href.startsWith('//')) return href;
  return base.replace(/\/$/, '') + href;
}

/** The redirects, each destination under `base`: Astro prefixes a redirect's route, never its target. */
export function redirectsUnder(base, redirects) {
  return Object.fromEntries(Object.entries(redirects).map(([from, to]) => [from, withBase(base, to)]));
}

const RAW_HREF = /(\shref=)(["'])((?:(?!\2)[^>])*)\2/gi;

/** rehype: a Markdown link, an element's `href` and the frontmatter's links (hero actions, `prev`, `next`) go under `base`. */
export function rehypeBase(base) {
  const visit = (node) => {
    if (node.type === 'element' && typeof node.properties?.href === 'string') {
      node.properties.href = withBase(base, node.properties.href);
    }
    // A `.md` page's HTML is still text here: @astrojs/markdown-remark runs rehype-raw after the site's plugins.
    if (node.type === 'raw') {
      node.value = node.value.replace(RAW_HREF, (_, name, quote, href) => `${name}${quote}${withBase(base, href)}${quote}`);
    }
    if (node.type === 'mdxJsxFlowElement' || node.type === 'mdxJsxTextElement') {
      for (const attribute of node.attributes ?? []) {
        if (attribute.type === 'mdxJsxAttribute' && attribute.name === 'href') {
          attribute.value = withBase(base, attribute.value);
        }
      }
    }
    for (const child of node.children ?? []) visit(child);
  };
  return (tree, file) => {
    visit(tree);
    // starlight-links-validator reads these links off this frontmatter; `Hero.astro` and the route middleware render them under the base.
    const frontmatter = file?.data?.astro?.frontmatter;
    for (const action of frontmatter?.hero?.actions ?? []) {
      action.link = withBase(base, action.link);
    }
    for (const side of ['prev', 'next']) {
      const link = frontmatter?.[side];
      if (typeof link?.link === 'string') link.link = withBase(base, link.link);
    }
  };
}

/** Starlight renders a frontmatter `prev`/`next` link as written: the pagination's goes under `base`, read off the frontmatter so a neighbour Starlight derived is left alone. */
export function paginationUnder(base, pagination, data) {
  for (const side of ['prev', 'next']) {
    const link = data[side]?.link;
    if (typeof link === 'string' && pagination[side]) pagination[side].href = withBase(base, link);
  }
}

const INLINE = /(<(script|style)\b[^>]*>)[^]*?(<\/\2>)/gi;
const TAG = /<[a-z][^\s>]*(?:[^>"']|"[^"]*"|'[^']*')*>/gi;
const URL_ATTRIBUTE = /\s(href|src)="(\/(?!\/)[^"]*)"/g;
const OPENING = /\srel="[^"]*\blatest-version\b/;

/**
 * The root-absolute `href`s and `src`s a built page holds outside `base`: each
 * reads another line. The one opening is a link that says so,
 * `rel="latest-version"` (RFC 5829), which the banner writes (`lines.mjs`).
 */
export function straysOf(base, html) {
  const strays = [];
  for (const [tag] of html.replace(INLINE, '$1$3').matchAll(TAG)) {
    if (OPENING.test(tag)) continue;
    for (const [, name, url] of tag.matchAll(URL_ATTRIBUTE)) {
      if (!url.startsWith(base)) strays.push(`${name}="${url}"`);
    }
  }
  return strays;
}

/** Astro integration: the build stops on a page holding a link out of `base`. `pagefind/` is the vendor's, not a page. */
export function linksUnderBase(base) {
  return {
    name: 'nestrs-links-under-base',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const root = fileURLToPath(dir);
        const strays = readdirSync(root, { recursive: true })
          .filter((file) => file.endsWith('.html') && !file.startsWith('pagefind'))
          .flatMap((file) => straysOf(base, readFileSync(join(root, file), 'utf8')).map((stray) => `${file}: ${stray}`));
        if (strays.length > 0) {
          throw new Error(
            `${strays.length} link(s) leave \`${base}\`, the path this build is served under; write each through \`withBase\` (docs/src/base.mjs):\n${strays.join('\n')}`,
          );
        }
      },
    },
  };
}
