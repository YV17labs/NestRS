// Astro puts `base` on its own routes and assets and leaves every URL an author
// writes alone: a line served under `/main/` would send each `/page/` link to
// the latest release's page. This file is where the site adds it.

import { readFileSync, readdirSync, statSync } from 'node:fs';
import { join, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { html, parse } from 'parse5';

/**
 * Whether `href` is root-absolute, the one kind a base moves: a string whose first character is `/` and whose second
 * is neither `/` nor `\`, which start a host. No other spelling is read: a leading space or control character, a
 * leading `\`, a scheme followed by one slash.
 */
const rooted = (href) => typeof href === 'string' && /^\/(?![\/\\])/.test(href);

/** `href` with `base` before it when it is root-absolute (`rooted`), as given otherwise. Called once, by whoever writes the URL: a second call doubles the base. */
export function withBase(base, href) {
  return rooted(href) ? base.replace(/\/$/, '') + href : href;
}

/** The redirects, each destination under `base`: Astro prefixes a redirect's route, never its target. */
export function redirectsUnder(base, redirects) {
  return Object.fromEntries(Object.entries(redirects).map(([from, to]) => [from, withBase(base, to)]));
}

/**
 * The attributes a URL is read in, as HTML names them: those the HTML Standard's attribute index gives exactly one
 * URL, then SVG's `xlink:href`. The URL is the whole value. `rehypeBase` rewrites these and `straysOf` checks these:
 * a name added here reaches both. What the list leaves out is said once, in `rehypeBase`'s doc comment.
 */
const URL_ATTRIBUTES = new Set(['action', 'cite', 'data', 'formaction', 'href', 'itemid', 'poster', 'src', 'xlink:href']);

/** Whether a hast property or a JSX attribute is one of them: HTML's name in any case (`formAction`, `itemId`), or `xLinkHref`, as hast and JSX spell `xlink:href`. */
const listed = (name) => URL_ATTRIBUTES.has(name.toLowerCase().replace(/^xlinkhref$/, 'xlink:href'));

// A page is read by the HTML Standard's parser (parse5), scripting off:
// a `<noscript>`'s content is markup, as a browser that runs no script reads it.
const READ = { sourceCodeLocationInfo: true, scriptingEnabled: false };
const { HTML } = html.NS;

/**
 * The elements a start tag opens in a built page, as the HTML parser reads it, in document order, a `<template>`'s
 * content included (a script clones it into the page). One the parser opens again from the same start tag, a
 * formatting element it reopens, is read once.
 */
export function elementsOf(page) {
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
  walk(parse(page, READ));
  return elements;
}

/** An attribute's name as HTML writes it, lower case: `xlink:href` for the one SVG reads in the XLink namespace. */
const nameOf = ({ prefix, name }) => (prefix ? `${prefix}:${name}` : name).toLowerCase();

/** The URLs an element of a built page holds, each `[name, url]`: the name as HTML writes it, the value as the parser read it. */
export const urlsOf = (element) => element.attrs.map((attribute) => [nameOf(attribute), attribute.value]).filter(([name]) => URL_ATTRIBUTES.has(name));

/** An element's attribute as the parser read it, character references decoded; `undefined` when it holds none of that name. */
export const attributeOf = (element, name) => element.attrs.find((attribute) => nameOf(attribute) === name)?.value;

/** The words of a space-separated attribute (`class`, `rel`). */
export const wordsOf = (value = '') => value.split(/[\t\n\f\r ]+/).filter(Boolean);

/** Whether an element declares the refresh pragma (HTML, `http-equiv` in its Refresh state): the page holding it is a redirect, which carries no line (`faults.mjs`). Its `content` is not read as a URL (`rehypeBase`). */
export const refreshes = (element) =>
  element.namespaceURI === HTML && element.tagName === 'meta' && attributeOf(element, 'http-equiv')?.toLowerCase() === 'refresh';

/** Whether an element says its URLs lead to the latest release: `latest-version` (RFC 5829), one word of its `rel`, in any case. */
const opens = (element) => wordsOf(attributeOf(element, 'rel')).some((word) => word.toLowerCase() === 'latest-version');

/**
 * Each URL a page's tree holds as the whole value of a listed attribute (`URL_ATTRIBUTES`), a property of a hast
 * element or an attribute of an MDX JSX element, replaced by what `move(url, node)` returns for it, the URL handed as
 * the tree holds it, a string or not, beside the node holding it. The walk `rehypeBase` and `rehypeRepository`
 * (repository.mjs) share; a `raw` node is not read.
 */
export function moveUrls(tree, move) {
  const visit = (node) => {
    if (node.type === 'element' && node.properties) {
      for (const name of Object.keys(node.properties)) {
        if (listed(name)) node.properties[name] = move(node.properties[name], node);
      }
    }
    if (node.type === 'mdxJsxFlowElement' || node.type === 'mdxJsxTextElement') {
      for (const attribute of node.attributes ?? []) {
        if (attribute.type === 'mdxJsxAttribute' && listed(attribute.name)) attribute.value = move(attribute.value, node);
      }
    }
    for (const child of node.children ?? []) visit(child);
  };
  visit(tree);
}

/**
 * rehype: a root-absolute URL (`rooted`) a page writes goes under `base` where it is the whole value of a listed
 * attribute (`URL_ATTRIBUTES`): a property of a hast element (a Markdown link or image, HTML in an `.mdx` page), a
 * string attribute of an MDX JSX element, a component's prop included, and the frontmatter's links (hero actions,
 * `prev`, `next`). `straysOf` reads the same list in the built page, so one left as written that names no file under
 * the base stops the build. Read by neither, and how an author writes each:
 * - the HTML of a `.md` page, a `raw` node here, left as written (the check reads it once built): a Markdown link
 *   or image, or the page as `.mdx`;
 * - a JSX expression (`href={…}`) and a prop the list does not name (`link="/x/"`): `withBase` in the expression,
 *   or in the component reading the prop;
 * - a spelling `rooted` does not read (a leading space or control character, a leading `\`, `https:/x/`): the URL
 *   from its first `/`;
 * - `srcset` and `imagesrcset` candidates, `ping`, `srcdoc`, an obsolete attribute (`background`, `longdesc`), CSS
 *   (`style`, `<style>`, an SVG presentation attribute such as `fill="url(/p.svg#g)"`), a refresh pragma's `content`
 *   and a value a script reads (`value`, `data-*`, a `<script>`'s body): in an `.mdx` page, an expression calling
 *   `withBase(import.meta.env.BASE_URL, '/x.png')`, imported from this file. A page that moved is an entry of
 *   its section's table under `redirects/`, never a pragma;
 * - a file that is not a page, a stylesheet under `_astro/` included (`pagesIn` reads pages alone): a stylesheet's
 *   `url()` is Vite's, which its *Public Base Path* says it puts under the base, and no build checks it.
 */
export function rehypeBase(base) {
  const under = (url) => withBase(base, url);
  return (tree, file) => {
    moveUrls(tree, under);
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

// What a page's URL resolves against: nestrs.dev's scheme and a host no page names (RFC 6761, `.invalid`), so a URL keeping this origin is the site's own.
export const ORIGIN = 'https://nestrs.invalid';

/**
 * The path below a build's root that `url` names on the page's own origin, as a browser resolves it (WHATWG URL: dot
 * segments resolved, `%2e` read as a dot, query and fragment dropped), then every escape of the path decoded once, the
 * base's own included, as a static server reads a request's path (`RequestPath`, crates/nest-rs-static-files);
 * `undefined` when it names another origin (a root-absolute URL whose second character is a tab or a newline, which
 * the URL parser skips: the next slash starts a host), leaves `base`, does not parse, or when that path holds a
 * malformed escape (a `%` two hex digits do not follow, or escapes whose bytes are not UTF-8: `RequestPath` refuses
 * either, so a file whose name holds a `%`, which a build may write, is linked with `%25`) or escapes a `/`, a `\` or
 * a NUL (`%2F`, `%5C`, `%00`): an escape separates nothing (RFC 3986 §2.2), so it would name a file whose name holds
 * one, which `RequestPath` refuses as an encoded separator or a control character. An escape of the query or the
 * fragment, malformed or not, is not read: a browser asks for the path alone. `base` names a directory, its slash
 * written or not.
 */
export function pathUnder(base, url) {
  const dir = base.replace(/\/?$/, '/');
  try {
    const { origin, pathname } = new URL(url, ORIGIN);
    if (origin !== ORIGIN || /%(?:2f|5c|00)/i.test(pathname)) return undefined;
    const path = decodeURIComponent(pathname);
    return path.startsWith(dir) ? path.slice(dir.length) : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Whether the build in `root` wrote what a path names: that file, or its directory's `index.html`. A path climbing out
 * of `root` (`..`), holding a NUL or too long for the filesystem to name (`ENAMETOOLONG`) names nothing it wrote.
 */
export function writtenIn(root) {
  const file = (path) => {
    try {
      return statSync(path, { throwIfNoEntry: false })?.isFile() === true;
    } catch (error) {
      if (error.code === 'ENAMETOOLONG') return false;
      throw error;
    }
  };
  return (path) => !path.includes('\0') && !path.split('/').includes('..') && (file(join(root, path)) || file(join(root, path, 'index.html')));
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
 * paths it wrote: one outside the base reads another line, one inside it is dead, carries the base twice or holds in
 * its path an escape that names no file (`pathUnder`). The page is read as the HTML parser reads it (`elementsOf`),
 * and a URL is the whole value of a listed attribute (`URL_ATTRIBUTES`), the list `rehypeBase` rewrites: this check is
 * what holds the HTML of a `.md` page, a component's output and Starlight's own. A redirect page is held by the
 * `<a href>` Astro writes its destination in. The one opening is an element that says so, `rel="latest-version"`
 * (RFC 5829), which the banner writes (`lines.mjs`). Each is `name="url"`, the URL as the parser read it, escaped as
 * JSON so a stray is one line.
 */
export function straysOf(base, page, written) {
  const strays = [];
  for (const element of elementsOf(page)) {
    if (opens(element)) continue;
    for (const [name, url] of urlsOf(element)) {
      if (!rooted(url)) continue;
      const path = pathUnder(base, url);
      if (path === undefined || !written(path)) strays.push(`${name}=${JSON.stringify(url)}`);
    }
  }
  return strays;
}

/** Each fault `check` finds in each page, `[file, content]`, as `<file>: <fault>`. */
export const faultsIn = (pages, check) => pages.flatMap(([file, content]) => check(content).map((fault) => `${file}: ${fault}`));

/** Stops a build on every section `[faults, sentence]` holding a fault: its count and its sentence, then each fault on a line. */
export function stopOn(...sections) {
  const lines = sections.flatMap(([faults, sentence]) => (faults.length > 0 ? [`${faults.length} ${sentence}`, ...faults] : []));
  if (lines.length > 0) throw new Error(lines.join('\n'));
}

/** Astro integration: the build stops on a page holding a URL that names no file it serves under `base`. */
export function linksUnderBase(base) {
  return {
    name: 'nestrs-links-under-base',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const root = fileURLToPath(dir);
        const written = writtenIn(root);
        stopOn([
          faultsIn(pagesIn(root), (html) => straysOf(base, html, written)),
          `URL(s) name no file this build serves under \`${base}\`. One written under the base is dead, carries the base twice, or holds in its path an escape that names no file. An escaped \`/\`, \`\\\` or NUL (\`%2F\`, \`%5C\`, \`%00\`) names none, so a \`/\` is written as itself. A malformed escape names none either, a \`%\` that two hex digits do not follow or escapes whose bytes are not UTF-8, so a \`%\` meant literally is written \`%25\`. One written without it was left as written: \`rehypeBase\` (docs/src/base.mjs) puts under the base a Markdown link or image, a URL attribute of an element in an \`.mdx\` page, a hero action, \`prev\` and \`next\`, and its doc comment lists what it does not read. Write the URL as a Markdown link or image, or as HTML in an \`.mdx\` page. Whatever else writes one (a component or the config for a URL of its own, a JSX expression, another frontmatter field) passes it through \`withBase\` (same file), once: a URL attribute a component receives as a string is already under the base.`,
        ]);
      },
    },
  };
}
