// Astro puts `base` on its own routes and assets and leaves every URL an author
// writes alone: a line served under `/main/` would send each `/page/` link to
// the latest release's page. This file is where the site adds it.

import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDeepStrictEqual } from 'node:util';
import { html, parse, parseFragment } from 'parse5';
import rehypeRaw from 'rehype-raw';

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

/** A URL: the whole value, which the URL parser trims and reads itself (`ROOTED`). */
const one = (value, f) => f(value);
/** Space-separated URLs. */
const spaced = (value, f) => value.replace(/\S+/g, (url) => f(url));
// A descriptor HTML keeps an image candidate for: a width or a height above zero, or a density.
const DESCRIPTOR = /^(?:\d*[1-9]\d*[wh]|(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][-+]?\d+)?x)$/;
/**
 * Whether HTML keeps an image candidate whose URL `rest` follows: one ending in commas has no descriptor, and any
 * other holds at most a width or a density, a height only beside a width. A candidate it drops is fetched by none.
 */
const kept = (rest) =>
  rest.startsWith(',') ||
  ['', 'w', 'x', 'hw'].includes(
    wordsOf(rest)
      .map((token) => (DESCRIPTOR.test(token) ? token.at(-1) : '?'))
      .sort()
      .join(''),
  );
/**
 * Image candidates (HTML, "parse a srcset attribute"): a URL runs to the next space, its descriptors to the next comma
 * outside parentheses. A candidate HTML drops (`kept`) holds no URL.
 */
const candidates = (value, f) =>
  value.replace(/([\s,]*)(\S*[^\s,])(,+|(?:[^,(]|\([^)]*\)?)*)/g, (_, lead, url, rest) => lead + (kept(rest) ? f(url) : url) + rest);
/**
 * CSS `url()` tokens (CSS Values, `<url>`; CSS Syntax, "consume a string token"). A quoted URL runs to its closing
 * quote, or to the end of the text when none closes it, and a line break before either makes it no URL; a bare one
 * runs to the `)` or the end of the text, spaces only around it: a space inside it, a quote, a `(` or a control code
 * makes it a bad URL, which is none. One holding a backslash, CSS's escape, is not the URL a browser reads: it is
 * left as written.
 */
const css = (value, f) =>
  value.replace(/(\burl\(\s*)(?:(["'])((?:(?!\2)[^\n\r\f])*)(?=\2|$)|([^"'()\t\n\f\r \x00-\x08\x0b\x0e-\x1f\x7f]+)(?=[\t\n\f\r ]*(?:\)|$)))/gi, (_, lead, quote = '', quoted, bare) => {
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

/**
 * Every attribute a browser reads a URL from, lower case, with the grammar of its value: those the HTML Standard's
 * attribute index gives a URL, then `style` (CSS `url()`) and SVG's `xlink:href`. A refresh pragma's `content` is read
 * by its element (`refreshes`). `rehypeBase` rewrites these and `straysOf` checks these: a row added here reaches both.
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
 * The changes that put under the base each URL `text` holds, one HTML node of a `.md` page parsed alone, as a
 * fragment: `[start, end, written]`, one per attribute and per `<style>` text. A value the parser read as written
 * takes what `under` adds and changes no other byte; one it decoded (a character reference, a CR) is written back
 * whole between double quotes, `&` and `"` escaped. HTML's `<style>` holds raw text; SVG's is read when it holds text
 * alone, as written.
 */
function editsUnder(text, under) {
  const edits = [];
  for (const element of elementsIn(parseFragment(text, READ))) {
    const { attrs, startTag, endTag } = element.sourceCodeLocation;
    const pragma = refreshes(element);
    for (const attribute of element.attrs) {
      const name = nameOf(attribute);
      const moved = attributeUrls(name, attribute.value, under, pragma);
      if (moved === attribute.value) continue;
      const { startOffset, endOffset } = attrs[name];
      const source = text.slice(startOffset, endOffset);
      const head = source.match(/^[^=]*=[\t\n\f\r ]*/)[0].length;
      const quote = /^["']/.exec(source.slice(head))?.[0] ?? '';
      const asWritten = source.slice(head + quote.length, source.length - quote.length) === attribute.value;
      const value = asWritten ? quote + moved + quote : `"${moved.replace(/&/g, '&amp;').replace(/"/g, '&quot;')}"`;
      edits.push([startOffset + head, endOffset, value]);
    }
    const sheet = sheetOf(element);
    if (sheet !== undefined) {
      // With no end tag, HTML's raw text runs to the end of the text, where parse5 records no end; SVG's ends where
      // whatever closed it starts, which parse5 records.
      const [start, end] = [startTag.endOffset, endTag ? endTag.startOffset : element.namespaceURI === HTML ? text.length : element.sourceCodeLocation.endOffset];
      const body = text.slice(start, end);
      const moved = element.namespaceURI === HTML || sheet === body ? css(body, under) : body;
      if (moved !== body) edits.push([start, end, moved]);
    }
  }
  return edits;
}

/** `text` with `edits` made, the last first so that no offset moves. */
const edited = (text, edits) =>
  edits.toSorted(([a], [b]) => b - a).reduce((out, [start, end, written]) => out.slice(0, start) + written + out.slice(end), text);

// The plugin Astro's Markdown processor ends with (`@astrojs/markdown-remark`), with no option, as it runs it: the
// page a tree builds, each HTML node parsed where it sits. It returns a new tree and leaves the one it is given alone.
const built = rehypeRaw();

/**
 * Whether `after`, a page as rehype-raw builds it, is `before` with URLs under the base and nothing else changed:
 * each attribute as it was or as `attributeUrls` moves it, each text as it was or, in a `<style>` outside `<math>`,
 * as `css` moves it. hast says no namespace, and inside `<math>` a `<style>` may be MathML's, which is no sheet.
 */
function movedOnly(before, after, under, sheet = false, math = false) {
  if (before.type !== after.type || before.tagName !== after.tagName) return false;
  if (typeof before.value === 'string') {
    return after.value === before.value || (sheet && before.type === 'text' && after.value === css(before.value, under));
  }
  const [was, is] = [before.properties ?? {}, after.properties ?? {}];
  const names = Object.keys(was);
  // hast holds `http-equiv` as a list of words.
  const pragma = before.tagName === 'meta' && [was.httpEquiv].flat().join(' ').toLowerCase() === 'refresh';
  const inMath = math || before.tagName === 'math';
  const [children, others] = [before.children ?? [], after.children ?? []];
  return (
    names.length === Object.keys(is).length &&
    names.every((name) => [was[name], attributeUrls(name, was[name], under, pragma)].some((value) => isDeepStrictEqual(is[name], value))) &&
    children.length === others.length &&
    children.every((child, at) => movedOnly(child, others[at], under, before.tagName === 'style' && !inMath, inMath)) &&
    (before.content ? Boolean(after.content) && movedOnly(before.content, after.content, under, false, inMath) : !after.content)
  );
}

/**
 * The HTML nodes of a `.md` page, each URL under the base where the built page holds it as one. `editsUnder` reads a
 * node alone, and the page may read it otherwise: as the text of a raw text element an earlier node left open, which
 * rehype-raw ends at the first end tag it meets, a Markdown element's included; inside an earlier node's `<svg>`; or
 * as the start of a `<style>` whose CSS runs on past the node, a sheet `movedOnly` holds moved whole or not at all.
 * So the page is built as written and as changed (`built`). The changes stay when the two differ by URLs alone
 * (`movedOnly`); otherwise each is tried alone and one that fails is put back as written. A change adds the base
 * inside one value or one `url()`, bytes no parse turns on, so those that hold alone hold together. A plugin that
 * runs between this one and rehype-raw is not seen.
 */
function htmlsUnder(tree, nodes, under) {
  const written = nodes.map((node) => node.value);
  const changes = written.flatMap((text, node) => editsUnder(text, under).map((edit) => ({ node, edit })));
  if (changes.length === 0) return;
  const before = built(tree);
  const holds = (kept) => {
    nodes.forEach((node, at) => {
      node.value = edited(written[at], kept.filter((change) => change.node === at).map((change) => change.edit));
    });
    return movedOnly(before, built(tree), under);
  };
  if (!holds(changes)) holds(changes.filter((change) => holds([change])));
}

/**
 * rehype: every URL a page writes as text goes under `base`: a Markdown link or image, each URL attribute
 * (`URL_ATTRIBUTES`) of an HTML element or an MDX one, all `htmlsUnder` reads in a `.md` page's HTML, and the
 * frontmatter's links (hero actions, `prev`, `next`). What it leaves as written, and how each is written so the
 * build's check (`straysOf`) passes:
 * - a JSX expression (`href={…}`), and a prop named otherwise than a URL attribute (`link="/x/"`): `withBase` in the
 *   expression, or in the component reading the prop;
 * - in an `.mdx` page, a `<style>` element's text and a refresh pragma's `content`: an expression calling `withBase`;
 * - in a `.md` page, the text of a `<style>` inside `<svg>` holding a character reference, a comment, a CDATA
 *   section or an element: CSS as plain text;
 * - in a `.md` page, the text of a `<style>` inside `<math>`: the `<style>` outside the `<math>`;
 * - in a `.md` page, whatever else the built page reads otherwise than the HTML node holding it, read alone
 *   (`htmlsUnder`), which is what Markdown does when it cuts an element across nodes. A paragraph holds each tag as
 *   a node and the text between two tags as its own. An HTML block ends at its first blank line, unless `<pre>`,
 *   `<script>`, `<style>` or `<textarea>` starts it: that one runs to its end tag. So every `url()` of a `<style>`
 *   is left once one of them lies past the node opening it: a `<style>` inside a paragraph, or one inside a block
 *   another tag starts (`<div>`) with a blank line before `</style>`. And an element is left where only an `<svg>`
 *   or a `<math>` an earlier block left open makes it markup (`<title>`, `<style>` and `<script>` hold text in
 *   HTML). Each is written whole in one HTML block: the outermost element from start tag to end tag with no blank
 *   line in it, or the `<style>` at the start of a line after a blank line, where its own block runs to
 *   `</style>`, blank lines included.
 */
export function rehypeBase(base) {
  const under = (url) => withBase(base, url);
  return (tree, file) => {
    // A `.md` page's HTML is still text here: @astrojs/markdown-remark runs rehype-raw after the site's plugins.
    const htmls = [];
    const visit = (node) => {
      if (node.type === 'raw') htmls.push(node);
      if (node.type === 'element' && node.properties) {
        for (const name of Object.keys(node.properties)) {
          node.properties[name] = attributeUrls(name, node.properties[name], under);
        }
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
    visit(tree);
    htmlsUnder(tree, htmls, under);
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
            `${strays.length} URL(s) name no file this build serves under \`${base}\`. One written under the base is dead, or carries the base twice. One written without it was left as written: \`rehypeBase\` (docs/src/base.mjs) puts under the base each URL a page writes as text, in its Markdown, its HTML, a string prop of an MDX element, a hero action, \`prev\` or \`next\`, and its doc comment lists what it leaves, each with how to write it. Whatever else writes a URL (a component or the config for one of its own, another frontmatter field) passes it through \`withBase\` (same file), once: a prop a component receives is already under the base.\n${strays.join('\n')}`,
          );
        }
      },
    },
  };
}
