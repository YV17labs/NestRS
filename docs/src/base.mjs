// Astro puts `base` on its own routes and assets and leaves every URL an author
// writes alone: a line served under `/main/` would send each `/page/` link to
// the latest release's page. This file is where the site adds it.

import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

/** Whether `href` is root-absolute: a path from the site's root, the one kind a base moves. */
const rooted = (href) => typeof href === 'string' && href.startsWith('/') && !href.startsWith('//');

/** `href` under `base` when it is root-absolute, as written otherwise. */
export function withBase(base, href) {
  return rooted(href) ? base.replace(/\/$/, '') + href : href;
}

/** The redirects, each destination under `base`: Astro prefixes a redirect's route, never its target. */
export function redirectsUnder(base, redirects) {
  return Object.fromEntries(Object.entries(redirects).map(([from, to]) => [from, withBase(base, to)]));
}

// An HTML text's comments, raw text elements (HTML 13.1.2: `script`, `style`, `textarea`, `title`, whose body
// is text whatever it looks like) and start tags, tried in that order.
const MARKUP =
  /<!--[^]*?-->|(<(script|style|textarea|title)(?=[\s/>])(?:[^>"']|"[^"]*"|'[^']*')*>)([^]*?<\/\2\s*>)|<[a-z][^\s>]*(?:[^>"']|"[^"]*"|'[^']*')*>/gi;
// One attribute of a start tag, its value double-quoted, single-quoted or bare.
const ATTRIBUTE = /(\s+)([^\s"'<>/=]+)(\s*=\s*)(?:(["'])([^]*?)\4|([^\s"'=<>`]+))/g;
const URL_ATTRIBUTES = new Set(['href', 'src']);

/**
 * `html` with each `href` and `src` its start tags hold through `f(url, name, tag)`; text, a comment and a raw
 * text element's body are left as written. `rehypeBase` rewrites and `straysOf` checks through this one reader.
 */
function htmlUrls(html, f) {
  const inTag = (tag) =>
    tag.replace(ATTRIBUTE, (attribute, lead, name, equals, quote = '', quoted, bare) =>
      URL_ATTRIBUTES.has(name.toLowerCase())
        ? `${lead}${name}${equals}${quote}${f(quoted ?? bare, name.toLowerCase(), tag)}${quote}`
        : attribute,
    );
  return html.replace(MARKUP, (match, open, _element, body) => {
    if (open) return inTag(open) + body;
    return match.startsWith('<!--') ? match : inTag(match);
  });
}

/** rehype: a Markdown link, an element's `href` and the frontmatter's links (hero actions, `prev`, `next`) go under `base`. */
export function rehypeBase(base) {
  const visit = (node) => {
    if (node.type === 'element' && typeof node.properties?.href === 'string') {
      node.properties.href = withBase(base, node.properties.href);
    }
    // A `.md` page's HTML is still text here: @astrojs/markdown-remark runs rehype-raw after the site's plugins.
    if (node.type === 'raw') {
      node.value = htmlUrls(node.value, (url, name) => (name === 'href' ? withBase(base, url) : url));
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

const OPENING = /\srel="[^"]*\blatest-version\b/;

/**
 * The root-absolute `href`s and `src`s a built page holds outside `base`: each
 * reads another line. The one opening is a link that says so,
 * `rel="latest-version"` (RFC 5829), which the banner writes (`lines.mjs`).
 */
export function straysOf(base, html) {
  const strays = [];
  htmlUrls(html, (url, name, tag) => {
    if (rooted(url) && !url.startsWith(base) && !OPENING.test(tag)) strays.push(`${name}="${url}"`);
    return url;
  });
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
