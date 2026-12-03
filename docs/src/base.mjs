// Astro puts `base` on its own routes and assets and leaves every URL an author
// writes alone: a line served under `/main/` would send each `/page/` link to
// the latest release's page. This file is where the site adds it.

import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { html, parse } from 'parse5';

// The scheme a page of the site is served over, nestrs.dev's. A URL that writes it and no host is read as if it
// wrote none (URL Standard, "special relative or authority state"); any other scheme leaves the site.
const SCHEME = 'https:';
// How the URL parser reads a URL's start on such a page (URL Standard, "basic URL parser"), once `opened` has
// dropped what it drops: `\` is a `/`, one slash is a path from the site's root, and two are a host.
const ROOTED = new RegExp(String.raw`^(?:${SCHEME})?[/\\](?![/\\])`, 'i');

/** `href` as the URL parser first reads it: leading C0 controls and spaces dropped, a tab or a newline skipped wherever it sits. */
const opened = (href) => href.replace(/^[\x00-\x20]+/, '').replace(/[\t\n\r]/g, '');

/** Whether `href` is root-absolute as a browser reads it: a path from the site's root, the one kind a base moves. */
const rooted = (href) => typeof href === 'string' && ROOTED.test(opened(href));

/** `href` with `base` before its first slash when it is root-absolute, as written otherwise. Called once, by whoever writes the URL: a second call doubles the base. */
export function withBase(base, href) {
  return rooted(href) ? href.replace(/[\/\\]/, (slash) => base.replace(/\/$/, '') + slash) : href;
}

/** The redirects, each destination under `base`: Astro prefixes a redirect's route, never its target. */
export function redirectsUnder(base, redirects) {
  return Object.fromEntries(Object.entries(redirects).map(([from, to]) => [from, withBase(base, to)]));
}

// An HTML text's comments, raw text elements (HTML 13.1.2: `script`, `style`, `textarea`, `title`, whose body
// is text whatever it looks like, up to its end tag) and start tags, tried in that order.
const MARKUP =
  /<!--[^]*?-->|(<(script|style|textarea|title)(?=[\s/>])(?:[^>"']|"[^"]*"|'[^']*')*>)([^]*?)(<\/\2\s*>)|<[a-z][^\s>]*(?:[^>"']|"[^"]*"|'[^']*')*>/gi;
// One attribute of a start tag, its value double-quoted, single-quoted or bare.
const ATTRIBUTE = /(\s+)([^\s"'<>/=]+)(\s*=\s*)(?:(["'])([^]*?)\4|([^\s"'=<>`]+))/g;
/** A URL: the whole value, which the URL parser trims and reads itself (`ROOTED`). */
const one = (value, f) => f(value);
/** Space-separated URLs. */
const spaced = (value, f) => value.replace(/\S+/g, (url) => f(url));
/** Image candidates (HTML, "parse a srcset attribute"): a URL runs to the next space, its descriptor to the next comma. */
const candidates = (value, f) =>
  value.replace(/([\s,]*)(\S*[^\s,])(,+|[^,]*)/g, (_, lead, url, rest) => lead + f(url) + rest);
/**
 * CSS `url()` tokens (CSS Values, `<url>`; CSS Syntax, "consume a string token"). A quoted URL runs to its closing
 * quote, or to the end of the text when none closes it, and a line break before either makes it no URL; a bare one
 * runs to a space, a quote or the `)`. One holding a backslash, CSS's escape, is not the URL a browser reads: it is
 * left as written.
 */
const css = (value, f) =>
  value.replace(/(\burl\(\s*)(?:(["'])((?:(?!\2)[^\n\r\f])*)(?=\2|$)|([^"')\s]+))/gi, (_, lead, quote = '', quoted, bare) => {
    const url = quoted ?? bare;
    return lead + quote + (url.includes('\\') ? url : f(url));
  });
/**
 * A refresh pragma's URL (HTML, "shared declarative refresh steps"): after a delay of digits and dots, and a `;`, a `,`
 * or whitespace, the rest of the value; after `url=`, up to its closing quote. A `u` starting anything else is the URL's.
 */
const refresh = (value, f) =>
  value.replace(
    /^([\t\n\f\r ]*(?:\d|(?=\.))[\d.]*(?=[;,\t\n\f\r ])[\t\n\f\r ]*[;,]?[\t\n\f\r ]*(?:url[\t\n\f\r ]*=[\t\n\f\r ]*)?)(?:(["'])([^]*?)(?=\2|$)|([^]*))/i,
    (_, lead, quote = '', quoted, bare) => lead + quote + f(quoted ?? bare),
  );
// A start tag declaring the refresh pragma: its `content` holds a URL, which no other `content` does.
const REFRESH = /\shttp-equiv\s*=\s*(["']?)refresh\1(?=[\s/>])/i;
/**
 * An attribute's value as the rewrite reads it, as written: `undefined`, not read, for one holding `&`, where HTML
 * starts reading a character reference. The parser run after the rewrite decodes it by a table of names this file
 * does not hold, so only a value holding none is the text a browser reads. The check reads what is left.
 */
const asWritten = (value) => (value.includes('&') ? undefined : value);

/**
 * Every attribute a browser reads a URL from, lower case, with the grammar of its value: those the HTML Standard's
 * attribute index gives a URL, then `style` (CSS `url()`) and SVG's `xlink:href`. A refresh pragma's `content` is read
 * by its tag (`REFRESH`) or its element (`refreshes`). `rehypeBase` rewrites these and `straysOf` checks these: a row
 * added here reaches both.
 */
const URL_ATTRIBUTES = new Map([
  ['action', one],
  ['cite', one],
  ['data', one],
  ['formaction', one],
  ['href', one],
  ['imagesrcset', candidates],
  ['itemid', one],
  ['ping', spaced],
  ['poster', one],
  ['src', one],
  ['srcset', candidates],
  ['style', css],
  ['xlink:href', one],
  // hast and JSX spell it `xLinkHref`.
  ['xlinkhref', one],
]);

/**
 * `value` with each URL it holds through `f` when `name` is a URL attribute, in HTML's spelling or hast's (`srcSet`),
 * or the `content` of a tag declaring the refresh pragma (`pragma`); as given otherwise.
 */
function attributeUrls(name, value, f, pragma = false) {
  const key = name.toLowerCase();
  const grammar = pragma && key === 'content' ? refresh : URL_ATTRIBUTES.get(key);
  if (!grammar) return value;
  if (Array.isArray(value)) return value.map((item) => attributeUrls(name, item, f, pragma));
  return typeof value === 'string' ? grammar(value, f) : value;
}

// A page is read by the HTML Standard's parser (parse5, which rehype-raw builds a `.md` page with), scripting off:
// a `<noscript>`'s content is markup, as a browser that runs no script reads it.
const READ = { sourceCodeLocationInfo: true, scriptingEnabled: false };
const { HTML, SVG } = html.NS;

/**
 * The elements a start tag opens under `root`, a parsed page or fragment, in document order, a `<template>`'s content
 * included (a script clones it into the page). One the parser opens again from the same start tag, a formatting
 * element it reopens, is read once.
 */
function elementsIn(root) {
  const elements = [];
  const seen = new Set();
  const walk = (node) => {
    for (const child of (node.content ?? node).childNodes ?? []) {
      const at = child.sourceCodeLocation?.startTag?.startOffset;
      if (at !== undefined && !seen.has(at)) elements.push(child);
      seen.add(at);
      walk(child);
    }
  };
  walk(root);
  return elements;
}

/** The elements of a built page, as the HTML parser reads it (`elementsIn`). */
export const elementsOf = (page) => elementsIn(parse(page, READ));

/** An attribute's name as HTML writes it, lower case: `xlink:href` for the one SVG reads in the XLink namespace. */
const nameOf = ({ prefix, name }) => (prefix ? `${prefix}:${name}` : name).toLowerCase();

/** An element's attribute as the parser read it, character references decoded; `undefined` when it holds none of that name. */
export const attributeOf = (element, name) => element.attrs.find((attribute) => nameOf(attribute) === name)?.value;

/** The words of a space-separated attribute (`class`, `rel`). */
export const wordsOf = (value = '') => value.split(/[\t\n\f\r ]+/).filter(Boolean);

/** Whether an element declares the refresh pragma (HTML, `http-equiv` in its Refresh state): its `content` holds a URL, and the page holding it is a redirect. */
export const refreshes = (element) =>
  element.namespaceURI === HTML && element.tagName === 'meta' && attributeOf(element, 'http-equiv')?.toLowerCase() === 'refresh';

/** Whether an element says its URLs lead to the latest release: `latest-version` (RFC 5829), one word of its `rel`, in any case. */
const opens = (element) => wordsOf(attributeOf(element, 'rel')).some((word) => word.toLowerCase() === 'latest-version');

/** The CSS of a `<style>` element, HTML's or SVG's: its child text, which inside `<svg>` the parser read as markup, references decoded. `undefined` for any other element. */
const sheetOf = (element) =>
  element.tagName === 'style' && (element.namespaceURI === HTML || element.namespaceURI === SVG)
    ? element.childNodes.map((child) => (child.nodeName === '#text' ? child.value : '')).join('')
    : undefined;

/**
 * `html`, the HTML a `.md` page writes, with each URL its start tags hold (`URL_ATTRIBUTES`, a refresh pragma's
 * `content`) and each `url()` of a `<style>` body through `f`; text, a comment and any other raw text element's body
 * are left as written, and so is a value `read` answers `undefined` for (`asWritten`).
 */
function htmlUrls(html, f, read) {
  const inTag = (tag) => {
    const pragma = REFRESH.test(tag);
    return tag.replace(ATTRIBUTE, (attribute, lead, name, equals, quote = '', quoted, bare) => {
      const value = read(quoted ?? bare);
      if (value === undefined) return attribute;
      const urls = attributeUrls(name, value, (url) => f(url, name.toLowerCase(), tag), pragma);
      return `${lead}${name}${equals}${quote}${urls}${quote}`;
    });
  };
  return html.replace(MARKUP, (match, open, element, body, end) => {
    if (open) return inTag(open) + (element.toLowerCase() === 'style' ? css(body, (url) => f(url, 'style', open)) : body) + end;
    return match.startsWith('<!--') ? match : inTag(match);
  });
}

/** rehype: every URL a page writes goes under `base`: a Markdown link or image, each URL attribute (`URL_ATTRIBUTES`) of an HTML element or an MDX one, all `htmlUrls` reads in a `.md` page's HTML, and the frontmatter's links (hero actions, `prev`, `next`). */
export function rehypeBase(base) {
  const under = (url) => withBase(base, url);
  const visit = (node) => {
    if (node.type === 'element' && node.properties) {
      for (const name of Object.keys(node.properties)) {
        node.properties[name] = attributeUrls(name, node.properties[name], under);
      }
    }
    // A `.md` page's HTML is still text here: @astrojs/markdown-remark runs rehype-raw after the site's plugins.
    if (node.type === 'raw') {
      node.value = htmlUrls(node.value, under, asWritten);
    }
    if (node.type === 'mdxJsxFlowElement' || node.type === 'mdxJsxTextElement') {
      for (const attribute of node.attributes ?? []) {
        if (attribute.type === 'mdxJsxAttribute') {
          attribute.value = attributeUrls(attribute.name, attribute.value, under);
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

// What a page's URL resolves against: the site's scheme and a host no page names (RFC 6761, `.invalid`), so a URL keeping this origin is the site's own.
const ORIGIN = `${SCHEME}//nestrs.invalid`;

/**
 * The path below a build's root that `url` names on the page's own origin, as a browser resolves it (WHATWG URL: dot
 * segments resolved, query and fragment dropped, escapes decoded); `undefined` when it names another origin (`//a.b/`,
 * `/\a.b/`, `http:/x/`), leaves `base`, does not parse or holds a malformed escape. `base` names a directory, its slash written or not.
 */
export function pathUnder(base, url) {
  const dir = base.replace(/\/?$/, '/');
  try {
    const { origin, pathname } = new URL(url, ORIGIN);
    return origin === ORIGIN && pathname.startsWith(dir) ? decodeURIComponent(pathname.slice(dir.length)) : undefined;
  } catch {
    return undefined;
  }
}

/** Whether the build in `root` wrote what a path names: that file, or its directory's `index.html`. */
export function writtenIn(root) {
  const file = (path) => statSync(path, { throwIfNoEntry: false })?.isFile() === true;
  return (path) => file(join(root, path)) || file(join(root, path, 'index.html'));
}

/** Each page a build wrote under `root`, as `[file, html]`, in the order of their paths. `pagefind/` is the vendor's, not a page. */
export function pagesIn(root) {
  return readdirSync(root, { recursive: true })
    .filter((file) => file.endsWith('.html') && !file.startsWith(`pagefind${sep}`))
    .sort()
    .map((file) => [file, readFileSync(join(root, file), 'utf8')]);
}

/**
 * The root-absolute URLs a built page holds that name no file the build serves under `base`, `written` saying which
 * paths it wrote: one outside the base reads another line, one inside it is dead or carries the base twice. The page
 * is read as the HTML parser reads it (`elementsOf`): each URL attribute (`URL_ATTRIBUTES`), a refresh pragma's
 * `content`, and the CSS of a `<style>` element (`sheetOf`), named `style`. The one opening is an element that says
 * so, `rel="latest-version"` (RFC 5829), which the banner writes (`lines.mjs`). Each is `name="url"`, the URL as the
 * parser read it, escaped as JSON so a stray is one line.
 */
export function straysOf(base, page, written) {
  const strays = [];
  for (const element of elementsOf(page)) {
    if (opens(element)) continue;
    const stray = (name) => (url) => {
      if (rooted(url)) {
        const path = pathUnder(base, url);
        if (path === undefined || !written(path)) strays.push(`${name}=${JSON.stringify(url)}`);
      }
      return url;
    };
    const pragma = refreshes(element);
    for (const attribute of element.attrs) {
      const name = nameOf(attribute);
      attributeUrls(name, attribute.value, stray(name), pragma);
    }
    css(sheetOf(element) ?? '', stray('style'));
  }
  return strays;
}

/** Astro integration: the build stops on a page holding a URL that names no file it serves under `base`. */
export function linksUnderBase(base) {
  return {
    name: 'nestrs-links-under-base',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const root = fileURLToPath(dir);
        const written = writtenIn(root);
        const strays = pagesIn(root).flatMap(([file, html]) => straysOf(base, html, written).map((stray) => `${file}: ${stray}`));
        if (strays.length > 0) {
          throw new Error(
            `${strays.length} URL(s) name no file this build serves under \`${base}\`. \`rehypeBase\` puts what a page writes under it: its body, hero actions, \`prev\`, \`next\` and each string prop of an MDX component. Whatever else writes one (a component or the config for a URL of its own, another frontmatter field) passes it through \`withBase\` (docs/src/base.mjs), once: a prop a component receives is already under the base.\n${strays.join('\n')}`,
          );
        }
      },
    },
  };
}
