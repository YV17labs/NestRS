// Astro puts `base` on its own routes and assets and leaves every URL an author
// writes alone: a line served under `/main/` would send each `/page/` link to
// the latest release's page. This file is where the site adds it.

import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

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
// The character references a serializer writes into an attribute's value: a numeric one, decimal or hexadecimal, and
// the five XML predefines as XML spells them. Astro writes `&amp;` and `&quot;`, rehype-stringify hexadecimal ones.
const REFERENCE = /&(?:#(?:[xX]([0-9a-fA-F]+)|([0-9]+));?|(amp|lt|gt|quot|apos);)/g;
const NAMED = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
// HTML, "numeric character reference end state": the numbers it reads through Windows-1252, each with its code point.
// 0x81, 0x8D, 0x8F, 0x90 and 0x9D are not in its table and keep their own.
const WINDOWS_1252 = new Map([
  [0x80, 0x20ac], [0x82, 0x201a], [0x83, 0x0192], [0x84, 0x201e], [0x85, 0x2026], [0x86, 0x2020], [0x87, 0x2021],
  [0x88, 0x02c6], [0x89, 0x2030], [0x8a, 0x0160], [0x8b, 0x2039], [0x8c, 0x0152], [0x8e, 0x017d],
  [0x91, 0x2018], [0x92, 0x2019], [0x93, 0x201c], [0x94, 0x201d], [0x95, 0x2022], [0x96, 0x2013], [0x97, 0x2014],
  [0x98, 0x02dc], [0x99, 0x2122], [0x9a, 0x0161], [0x9b, 0x203a], [0x9c, 0x0153], [0x9e, 0x017e], [0x9f, 0x0178],
]);

/**
 * An attribute's value with those references decoded, as HTML decodes them. A number that is no code point (0, a
 * surrogate, above U+10FFFF) is U+FFFD, and 0x80 to 0x9F are read through `WINDOWS_1252`. Any other named reference is
 * left as written: reading one takes the HTML Standard's table of names.
 */
function decoded(value) {
  return value.replace(REFERENCE, (_, hex, decimal, name) => {
    if (name) return NAMED[name];
    const point = Number.parseInt(hex ?? decimal, hex ? 16 : 10);
    const none = point === 0 || point > 0x10ffff || (point >= 0xd800 && point <= 0xdfff);
    return none ? '�' : String.fromCodePoint(WINDOWS_1252.get(point) ?? point);
  });
}

/**
 * An attribute's value as the rewrite reads it, as written: `undefined`, not read, for one holding `&`, where HTML
 * starts reading a character reference. The parser run after the rewrite decodes it by a table of names this file
 * does not hold, so only a value holding none is the text a browser reads. The check reads what is left.
 */
const asWritten = (value) => (value.includes('&') ? undefined : value);

/**
 * Every attribute a browser reads a URL from, lower case, with the grammar of its value: those the HTML Standard's
 * attribute index gives a URL, then `style` (CSS `url()`) and SVG's `xlink:href`. A refresh pragma's `content` is read
 * by its tag (`REFRESH`). `rehypeBase` rewrites these and `straysOf` checks these: a row added here reaches both.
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

/** The start tags of `html`, in order; a comment and a raw text element's body hold none. */
export function tagsOf(html) {
  return [...html.matchAll(MARKUP)].flatMap(([match, open]) => (open ? [open] : match.startsWith('<!--') ? [] : [match]));
}

/** Whether a start tag declares the refresh pragma: the page holding it is a redirect. */
export const refreshes = (tag) => REFRESH.test(tag);

/**
 * `html` with each URL its start tags hold (`URL_ATTRIBUTES`, a refresh pragma's `content`) and each `url()` of a
 * `<style>` body, named `style`, through `f(url, name, tag)`; text, a comment and any other raw text element's body
 * are left as written. `rehypeBase` rewrites and `straysOf` checks through this one reader. `read` is how an
 * attribute's value is read before its URLs are, `undefined` for a value it does not read, which is
 * left as written whole: `asWritten` for the rewrite, which returns the HTML and decodes no character reference;
 * `decoded` for the check, which reads it as a browser does and discards what this returns.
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

const OPENING = /\srel="[^"]*\blatest-version\b/;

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
 * The root-absolute URLs a built page holds (`htmlUrls`) that name no file the build serves under `base`, `written`
 * saying which paths it wrote: one outside the base reads another line, one inside it is dead or carries the base
 * twice. The one opening is a link that says so, `rel="latest-version"` (RFC 5829), which the banner writes (`lines.mjs`).
 * Each is `name="url"`, the URL as the check read it (`decoded`), escaped as JSON so a stray is one line.
 */
export function straysOf(base, html, written) {
  const strays = [];
  htmlUrls(
    html,
    (url, name, tag) => {
      if (rooted(url) && !OPENING.test(tag)) {
        const path = pathUnder(base, url);
        if (path === undefined || !written(path)) strays.push(`${name}=${JSON.stringify(url)}`);
      }
      return url;
    },
    decoded,
  );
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
