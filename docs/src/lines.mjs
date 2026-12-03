// The documented lines of nestrs.dev, as one build sees them
// (.claude/decisions/docs-line-per-branch.md). A line is one branch's docs:
// `main`, the unreleased one, or `<major>.x`, read off `release/<major>.x`.
// The highest major is the latest release, served at the bare URL; every other
// line is served under its own name.
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { pagesIn, refreshes, tagsOf } from './base.mjs';

const UNRELEASED = 'main';
const RELEASED = /^(0|[1-9]\d*)\.x$/;
const major = (name) => Number(name.slice(0, -2));

/** The lines the environment declares; `null` for a build of one tree alone. */
export function readLines(env) {
  if (!env.DOCS_LINE) return null;
  const names = [...new Set((env.DOCS_LINES ?? '').split(/\s+/).filter(Boolean))];
  for (const name of names) {
    if (name !== UNRELEASED && !RELEASED.test(name)) {
      throw new Error(`DOCS_LINES names \`${name}\`: a line is \`main\` or \`<major>.x\``);
    }
  }
  if (!names.includes(env.DOCS_LINE)) {
    throw new Error(`DOCS_LINE is \`${env.DOCS_LINE}\`, which DOCS_LINES does not name`);
  }
  const released = names.filter((name) => name !== UNRELEASED).sort((a, b) => major(a) - major(b));
  if (released.length === 0) {
    throw new Error('DOCS_LINES names no released line: the bare URL would serve nothing');
  }
  const lines = {
    line: env.DOCS_LINE,
    latest: released.at(-1),
    names: names.includes(UNRELEASED) ? [...released, UNRELEASED] : released,
  };
  const base = env.ASTRO_BASE || '/';
  if (base !== baseOf(lines, lines.line)) {
    throw new Error(`ASTRO_BASE is \`${base}\`, and line \`${lines.line}\` is served at \`${baseOf(lines, lines.line)}\``);
  }
  return lines;
}

/** `latest`, `unreleased` or `older`. */
export function kindOf(lines, name) {
  if (name === UNRELEASED) return 'unreleased';
  return name === lines.latest ? 'latest' : 'older';
}

/** Where a line is served: the latest release at the root, any other under its name. */
export function baseOf(lines, name) {
  return name === lines.latest ? '/' : `/${name}/`;
}

/** The branch a line's pages are committed on. */
export function branchOf(name) {
  return name === UNRELEASED ? 'main' : `release/${name}`;
}

/** The line a branch documents, `branchOf`'s inverse; `undefined` for a branch that is no line's. */
export function lineOf(branch) {
  if (branch === UNRELEASED) return UNRELEASED;
  const name = branch.startsWith('release/') ? branch.slice('release/'.length) : '';
  return RELEASED.test(name) ? name : undefined;
}

/**
 * Whether a line serves a page, read from its build under `dir`. `undefined`
 * for a line not built yet: lines build oldest first, so it is a newer one,
 * and a newer line serves or redirects every path an older one served (held by
 * the Docs job).
 */
export function builtPages(dir) {
  return (line, id) => {
    if (!dir || !existsSync(join(dir, line))) return undefined;
    return existsSync(join(dir, line, id, 'index.html'));
  };
}

/** The same page in `target`, or `target`'s home when it does not serve it. */
export function hrefIn(lines, target, id, built) {
  const home = baseOf(lines, target);
  if (id === '' || id === '404' || built(target, id) === false) return home;
  return `${home}${id}/`;
}

/** The banner of a page that is not the latest release's, as HTML; one constant sentence per kind. */
export function bannerOf(lines, id, built) {
  const kind = kindOf(lines, lines.line);
  if (kind === 'latest') return undefined;
  const says =
    kind === 'unreleased'
      ? 'This page documents unreleased work on the <code>main</code> branch, which no release holds yet.'
      : `This page documents NestRS ${lines.line}, an older major.`;
  // `rel="latest-version"` (RFC 5829) is the one link a build lets out of its base (`straysOf`, base.mjs).
  const href = hrefIn(lines, lines.latest, id, built);
  return `<span data-line="${lines.line}">${says} Read <a rel="latest-version" href="${href}">the latest release's docs</a>.</span>`;
}

/**
 * Whether a page is the site's one home, which carries its identity (JSON-LD):
 * the latest release's, or a build of one tree's. A home's id is the empty
 * string: `index.mdx` sits at the collection root.
 */
export function isSiteHome(lines, id) {
  return id === '' && (!lines || lines.line === lines.latest);
}

/** The latest release's same page, for a page of another line it serves too; `undefined` keeps the page's own URL. */
export function canonicalOf(lines, id, built) {
  if (lines.line === lines.latest || id === '404' || built(lines.latest, id) === false) return undefined;
  return hrefIn(lines, lines.latest, id, built);
}

/** Starlight writes the canonical link and `og:url` from one URL: both are pointed at `href`. */
export function canonicalize(head, href) {
  for (const { tag, attrs } of head) {
    if (tag === 'link' && attrs?.rel === 'canonical') attrs.href = href;
    if (tag === 'meta' && attrs?.property === 'og:url') attrs.content = href;
  }
}

/** The select's options, newest line first. */
export function optionsOf(lines, id, built) {
  return [...lines.names].reverse().map((name) => ({
    label: name,
    value: hrefIn(lines, name, id, built),
    selected: name === lines.line,
  }));
}

const SELECT = /^<nestrs-line-select[\s>]/i;
// The group Starlight's `Header.astro` hides below 50rem, which the select must stay out of.
const HIDDEN_GROUP = /\sclass="(?:[^"]*\s)?right-group[\s"]/;
const BANNER = /\sdata-line="([^"]*)"/;

/**
 * What a page a versioned build rendered gets wrong in carrying its line: the select once, ahead of the header
 * group Starlight hides below 50rem, and the banner on every line but the latest release. A redirect carries neither.
 */
export function faultsOf(lines, html) {
  const tags = tagsOf(html);
  if (tags.some(refreshes)) return [];
  const faults = [];
  const selects = tags.flatMap((tag, index) => (SELECT.test(tag) ? [index] : []));
  const group = tags.findIndex((tag) => HIDDEN_GROUP.test(tag));
  if (selects.length !== 1) faults.push(`the version select renders ${selects.length} times, not once`);
  if (group === -1) faults.push('no `right-group`, the header group Starlight hides below 50rem: the select is placed against it');
  else if (selects[0] > group) faults.push('the version select renders in `right-group`, the header group Starlight hides below 50rem');
  const banners = tags.flatMap((tag) => tag.match(BANNER)?.[1] ?? []);
  const expected = lines.line === lines.latest ? [] : [lines.line];
  if (banners.join() !== expected.join()) {
    faults.push(`the line banner renders for [${banners.join(', ')}], not for [${expected.join(', ')}]`);
  }
  return faults;
}

/** Astro integration: a versioned build stops on a page that does not carry its line (`faultsOf`). Nothing in a build of one tree. */
export function lineOnEveryPage(lines) {
  return {
    name: 'nestrs-line-on-every-page',
    hooks: {
      'astro:build:done': ({ dir }) => {
        if (!lines) return;
        const faults = pagesIn(fileURLToPath(dir)).flatMap(([file, html]) => faultsOf(lines, html).map((fault) => `${file}: ${fault}`));
        if (faults.length > 0) {
          throw new Error(
            `${faults.length} fault(s) in how the pages of line \`${lines.line}\` carry it (docs/src/lines.mjs, \`faultsOf\`):\n${faults.join('\n')}`,
          );
        }
      },
    },
  };
}

export const LINES = readLines(process.env);
export const BUILT = builtPages(process.env.DOCS_BUILT);
