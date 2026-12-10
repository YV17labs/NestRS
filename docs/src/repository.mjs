// A page of a line shows that line's code: a link to a file or a folder of the
// repository is written at `HEAD`, and this file puts it at the branch the
// build's pages are committed on, as base.mjs puts a site URL under the line's
// base (.claude/decisions/docs-line-per-branch.md, 2026-12-09).

import { fileURLToPath } from 'node:url';
import { ORIGIN, elementsOf, moveUrls, pagesIn, urlsOf } from './base.mjs';

/** The repository's home, no view. */
export const REPOSITORY = 'https://github.com/YV17labs/NestRS';

const { hostname: HOST, pathname } = new URL(REPOSITORY);
const [OWNER, NAME] = pathname.slice(1).toLowerCase().split('/');

/** The hosts GitHub serves the repository's pages on, `www.` redirecting to the bare one. */
const HOSTS = [HOST, `www.${HOST}`];

/** The host GitHub serves a file's bytes from at a ref, with no view: `<owner>/<name>/<ref>/<path>`. */
const RAW_HOST = 'raw.githubusercontent.com';

/** The views GitHub shows a file or a folder in at a ref, `<view>/<ref>/<path>`: the closed list the rewrite moves and the checks read. */
const VIEWS = ['tree', 'blob', 'raw', 'blame', 'commits'];

/** What a page writes where the ref goes: git's name for the commit checked out. */
const WRITTEN = 'HEAD';

/** Each URL a ref follows, in the one spelling a page writes: each view of the repository, then its raw files. */
const BEFORE_REF = [...VIEWS.map((view) => `${REPOSITORY}/${view}`), `https://${RAW_HOST}${pathname}`];

/**
 * `url` at `ref` when it is a link into the repository written at `HEAD`, one of `BEFORE_REF` then `/HEAD` followed
 * by nothing, a `/`, a `?` or a `#`; as given otherwise, a non-string included. No other spelling is moved (another
 * case, `http:`, `www.`, no scheme, a leading space). Called once, by whoever writes the URL.
 */
export function atRef(ref, url) {
  if (typeof url !== 'string') return url;
  for (const before of BEFORE_REF) {
    const written = `${before}/${WRITTEN}`;
    if (!url.startsWith(written)) continue;
    const rest = url.slice(written.length);
    if (rest === '' || '/?#'.includes(rest[0])) return `${before}/${ref}${rest}`;
  }
  return url;
}

/**
 * A URL a browser resolves (WHATWG URL, against an https origin) to a file or a folder of the repository, as
 * `{ view, refPath }`: the view (`raw` on the raw host) and what follows it, `<ref>/<path>`; `undefined` for any other
 * URL and a non-string. The host is read as the URL parser gives it (its case, a userinfo and a port aside), the owner
 * and the name ASCII case aside as GitHub matches them, the view as written. Not read: another host
 * (`github.com.`, `gist.github.com`), another view (`edit`, the config's), an escape in the owner, the name or the view.
 */
function linkOf(url) {
  if (typeof url !== 'string') return undefined;
  let parsed;
  try {
    parsed = new URL(url, ORIGIN);
  } catch {
    return undefined;
  }
  if (!['http:', 'https:'].includes(parsed.protocol)) return undefined;
  const [owner = '', name = '', ...rest] = parsed.pathname.slice(1).split('/');
  if (owner.toLowerCase() !== OWNER || name.toLowerCase() !== NAME) return undefined;
  if (parsed.hostname === RAW_HOST) return { view: 'raw', refPath: rest.join('/') };
  const [view, ...refPath] = rest;
  if (!HOSTS.includes(parsed.hostname) || !VIEWS.includes(view)) return undefined;
  return { view, refPath: refPath.join('/') };
}

/** What follows the view, `<ref>/<path>`, in a URL naming a file or a folder of the repository (`linkOf`); `undefined` for any other. */
export function refPathOf(url) {
  return linkOf(url)?.refPath;
}

/**
 * rehype: a link a page writes into the repository at `HEAD` (`atRef`) goes to `ref` where it is the whole value of a
 * listed attribute (base.mjs `URL_ATTRIBUTES`), on a hast element or an MDX JSX element, by the walk `rehypeBase` takes
 * (`moveUrls`). Any other URL naming a file or a folder of the repository (`refPathOf`), at a ref of the page's own,
 * the build's included, or in another spelling of `HEAD`, stops the build, each on a line. Read by neither, as by
 * `rehypeBase`, and held once built by `linksAtRef`: the HTML of a `.md` page, a JSX expression, a prop the list does
 * not name, a frontmatter link; text in a code block is no link.
 */
export function rehypeRepository(ref) {
  return (tree) => {
    const refused = [];
    moveUrls(tree, (url) => {
      const moved = atRef(ref, url);
      if (moved === url && refPathOf(url) !== undefined) refused.push(JSON.stringify(url));
      return moved;
    });
    if (refused.length > 0) {
      throw new Error(
        `${refused.length} link(s) name a file or a folder of the repository at a ref of their own. A page of a line shows that line's code: write \`${REPOSITORY}/tree/HEAD/<path>\` for a folder and \`${REPOSITORY}/blob/HEAD/<path>\` for a file, in that spelling, and the site puts the branch its pages are built from where \`HEAD\` stands (\`rehypeRepository\`, docs/src/repository.mjs).\n${refused.join('\n')}`,
      );
    }
  };
}

/** Whether `<ref>/<path>` (`refPathOf`) is at `ref`: that ref, then nothing or a `/`. */
const at = (ref, path) => path === ref || path.startsWith(`${ref}/`);

/**
 * The URLs a built page holds that name a file or a folder of the repository (`refPathOf`) at another ref than `ref`,
 * each `name="url"`, the URL escaped as JSON. The page is read as the HTML parser reads it (base.mjs `elementsOf`,
 * `urlsOf`): this check holds what `rehypeRepository` does not read (the HTML of a `.md` page, a component's output, a
 * JSX expression, a frontmatter link) and a link left at `HEAD`.
 */
export function otherRefsOf(ref, page) {
  return elementsOf(page)
    .flatMap(urlsOf)
    .filter(([, url]) => {
      const path = refPathOf(url);
      return path !== undefined && !at(ref, path);
    })
    .map(([name, url]) => `${name}=${JSON.stringify(url)}`);
}

/** Astro integration: the build stops on a page holding a URL into the repository at another ref than `ref` (`otherRefsOf`). */
export function linksAtRef(ref) {
  return {
    name: 'nestrs-links-at-ref',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const faults = pagesIn(fileURLToPath(dir)).flatMap(([file, html]) => otherRefsOf(ref, html).map((fault) => `${file}: ${fault}`));
        if (faults.length > 0) {
          throw new Error(
            `${faults.length} URL(s) name a file or a folder of the repository at another ref than \`${ref}\`, the branch this build's pages are committed on. \`rehypeRepository\` (docs/src/repository.mjs) puts there a link a page writes at \`HEAD\`, as a Markdown link or as HTML in an \`.mdx\` page. Whatever else writes one (a component, the config, a JSX expression, a frontmatter field) passes it, written at \`HEAD\`, through \`atRef\` (same file) with \`refOf(LINES)\` (docs/src/lines.mjs), once. The HTML of a \`.md\` page is not moved: write a Markdown link, or the page as \`.mdx\`.\n${faults.join('\n')}`,
          );
        }
      },
    },
  };
}
