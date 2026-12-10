// A page of a line shows that line's code: a link to a file or a folder of the
// repository is written at `HEAD`, and this file puts it at its line's branch,
// `main` for a build of one tree alone, as base.mjs puts a site URL under the
// line's base (.claude/decisions/docs-line-per-branch.md, 2026-12-09).

import { existsSync, lstatSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { ORIGIN, elementsOf, faultsIn, moveUrls, pagesIn, stopOn, urlsOf } from './base.mjs';

/** The repository's home, no view. */
export const REPOSITORY = 'https://github.com/YV17labs/NestRS';

const { hostname: HOST, pathname } = new URL(REPOSITORY);
const [OWNER, NAME] = pathname.slice(1).toLowerCase().split('/');

/** The hosts GitHub serves the repository's pages on, `www.` redirecting to the bare one. */
const HOSTS = [HOST, `www.${HOST}`];

/** The host GitHub serves a file's bytes from at a ref, with no view: `<owner>/<name>/<ref>/<path>`. */
const RAW_HOST = 'raw.githubusercontent.com';

/**
 * The views GitHub shows a file or a folder in at a ref, `<view>/<ref>/<path>`, each with the kind of path it shows
 * (`undefined`: either): the closed list the rewrite moves and the checks read.
 */
const VIEWS = { tree: 'folder', blob: 'file', raw: 'file', blame: 'file', commits: undefined };

/** What a page writes where the ref goes: git's name for the commit checked out. */
const WRITTEN = 'HEAD';

/** Each URL a ref follows, in the one spelling a page writes: each view of the repository, then its raw files. */
const BEFORE_REF = [...Object.keys(VIEWS).map((view) => `${REPOSITORY}/${view}`), `https://${RAW_HOST}${pathname}`];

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
 * A URL of the repository as the URL parser reads it (WHATWG URL, against `base`): its host, the segments after the
 * owner and the name, and its fragment with its `#`; `undefined` for any other and for a scheme but `http:` and
 * `https:`. The owner and the name are read ASCII case aside, as GitHub matches them, an escape in either naming
 * neither.
 */
function partsOf(url, base) {
  let parsed;
  try {
    parsed = new URL(url, base);
  } catch {
    return undefined;
  }
  if (!['http:', 'https:'].includes(parsed.protocol)) return undefined;
  const [owner = '', name = '', ...rest] = parsed.pathname.slice(1).split('/');
  if (owner.toLowerCase() !== OWNER || name.toLowerCase() !== NAME) return undefined;
  return { hostname: parsed.hostname, rest, hash: parsed.hash };
}

/**
 * A URL a browser resolves (against an https origin) to a file or a folder of the repository (`partsOf`), as
 * `{ view, refPath, hash }`: the view (`raw` on the raw host), what follows it, `<ref>/<path>`, and the fragment;
 * `undefined` for any other URL and a non-string. The host is read as the URL parser gives it (its case, a userinfo
 * and a port aside), the view as written. Not read: another host (`github.com.`, `gist.github.com`), another view
 * (`edit`, the config's), an escape in the view.
 */
function linkOf(url) {
  const parts = typeof url === 'string' ? partsOf(url, ORIGIN) : undefined;
  if (parts === undefined) return undefined;
  const { hostname, rest, hash } = parts;
  if (hostname === RAW_HOST) return { view: 'raw', refPath: rest.join('/'), hash };
  const [view, ...refPath] = rest;
  if (!HOSTS.includes(hostname) || !Object.hasOwn(VIEWS, view)) return undefined;
  return { view, refPath: refPath.join('/'), hash };
}

/** What follows the view, `<ref>/<path>`, in a URL naming a file or a folder of the repository (`linkOf`); `undefined` for any other. */
export function refPathOf(url) {
  return linkOf(url)?.refPath;
}

/** A commit's full SHA, the one ref a page names besides `HEAD`: it never moves. */
const COMMIT = /^[0-9a-f]{40}$/;

/** Whether `<ref>/<path>` (`refPathOf`) is at a commit's full SHA. */
const fixed = (refPath) => COMMIT.test(refPath.split('/')[0]);

/** Whether a fragment names a line of a file, as GitHub writes one (`#L10`, `#L10-L20`, `#L3C2-L4C1`). */
const LINE = /^#L\d/;

/** `node`'s one child, when it is a text reading `url` (an autolink, a bare URL GFM links), made to read `moved`. */
function showMoved(node, url, moved) {
  const [text, ...others] = node.children ?? [];
  if (others.length === 0 && text?.type === 'text' && text.value === url) text.value = moved;
}

/**
 * rehype: a link a page writes into the repository at `HEAD` (`atRef`) goes to `ref` where it is the whole value of a
 * listed attribute (base.mjs `URL_ATTRIBUTES`), on a hast element or an MDX JSX element, by the walk `rehypeBase` takes
 * (`moveUrls`), and a link's one text reading that URL reads where it leads. Any other URL naming a file or a folder
 * of the repository (`refPathOf`) stops the build, each on a line: at a ref of the page's own, the build's included,
 * or in another spelling of `HEAD`, but for a commit's full SHA, which never moves; at `HEAD` with a line's fragment
 * (`#L…`), which the next commit moves. Read by neither, as by `rehypeBase`, and held once built by `linksAtRef`: the
 * HTML of a `.md` page, a JSX expression, a prop the list does not name, a frontmatter link; text in a code block is no
 * link.
 */
export function rehypeRepository(ref) {
  return (tree) => {
    const refused = [];
    const anchored = [];
    moveUrls(tree, (url, node) => {
      const link = linkOf(url);
      if (link === undefined) return url;
      const moved = atRef(ref, url);
      if (moved === url) {
        if (!fixed(link.refPath)) refused.push(JSON.stringify(url));
        return url;
      }
      if (LINE.test(link.hash)) anchored.push(JSON.stringify(url));
      showMoved(node, url, moved);
      return moved;
    });
    stopOn(
      [
        refused,
        `link(s) name a file or a folder of the repository at a ref of their own. A page of a line shows that line's code: write \`${REPOSITORY}/tree/HEAD/<path>\` for a folder and \`${REPOSITORY}/blob/HEAD/<path>\` for a file, in that spelling, and the site puts its line's branch where \`HEAD\` stands (\`rehypeRepository\`, docs/src/repository.mjs).`,
      ],
      [
        anchored,
        "link(s) at `HEAD` name a line of a file (`#L…`), which the next commit moves. A page links the file: name what it points at in the text, or link the line at a commit's full SHA, which never moves (`rehypeRepository`, docs/src/repository.mjs).",
      ],
    );
  };
}

/** Whether a word of a command is the repository's URL, as `git clone` takes it: on its host, ASCII case aside, a `.git` or a `/` after it. */
function isRepository(word) {
  const parts = partsOf(word.replace(/(\.git)?\/?$/, ''));
  return parts !== undefined && HOSTS.includes(parts.hostname) && parts.rest.length === 0;
}

/** A `git clone` command, then its words: they run to the end of its line or to the shell's next command. */
const CLONE = /(\bgit\s+clone)(?=\s)([^\n&|;]*)/g;

/** A word naming the branch `git clone` checks out: `--branch`, `--branch=<name>`, `-b`, `-b<name>`. */
const BRANCH = /^(--branch(=|$)|-b)/;

/**
 * remark: each `git clone` of the repository (`isRepository`) in a code block clones `ref`, `--branch <ref>` put after
 * `clone`, before Expressive Code renders the block; one naming a branch of its own stops the build, each on a line. Not
 * read: inline code, a clone over SSH (`git@github.com:…`), a command continued on the next line.
 */
export function remarkClone(ref) {
  return (tree) => {
    const refused = [];
    const visit = (node) => {
      if (node.type === 'code') {
        node.value = node.value.replace(CLONE, (command, clone, rest) => {
          const words = rest.trim().split(/\s+/);
          if (!words.some(isRepository)) return command;
          if (words.some((word) => BRANCH.test(word))) {
            refused.push(JSON.stringify(command.trim()));
            return command;
          }
          return `${clone} --branch ${ref}${rest}`;
        });
      }
      for (const child of node.children ?? []) visit(child);
    };
    visit(tree);
    stopOn([
      refused,
      `clone(s) of the repository name a branch of their own. A page of a line clones that line's branch: write \`git clone ${REPOSITORY}\`, and the site puts \`--branch\` and its line's branch after \`clone\` (\`remarkClone\`, docs/src/repository.mjs).`,
    ]);
  };
}

/** Whether `<ref>/<path>` (`refPathOf`) is at `ref`: that ref, then nothing or a `/`. */
const at = (ref, path) => path === ref || path.startsWith(`${ref}/`);

/** The URLs a built page holds that name a file or a folder of the repository, each `{ link, fault }`: what `linkOf` reads, and `name="url"`, the URL escaped as JSON. */
const repositoryLinksOf = (page) =>
  elementsOf(page)
    .flatMap(urlsOf)
    .map(([name, url]) => ({ link: linkOf(url), fault: `${name}=${JSON.stringify(url)}` }))
    .filter(({ link }) => link !== undefined);

/** The faults among `links` (`repositoryLinksOf`) whose link `faulty` holds of. */
const faultsAmong = (links, faulty) => links.filter(({ link }) => faulty(link)).map(({ fault }) => fault);

/** Whether a link is at another ref than `ref`, and no commit's full SHA. */
const otherRef = (ref) => ({ refPath }) => !at(ref, refPath) && !fixed(refPath);

/** Whether a link names a line of a file (`#L…`) at `ref`. */
const lineAnchor = (ref) => ({ refPath, hash }) => at(ref, refPath) && LINE.test(hash);

/**
 * The URLs a built page holds that name a file or a folder of the repository (`refPathOf`) at another ref than `ref`
 * and no commit's full SHA, each `name="url"`, the URL escaped as JSON. The page is read as the HTML parser reads it
 * (base.mjs `elementsOf`, `urlsOf`): this check holds what `rehypeRepository` does not read (the HTML of a `.md` page,
 * a component's output, a JSX expression, a frontmatter link) and a link left at `HEAD`.
 */
export function otherRefsOf(ref, page) {
  return faultsAmong(repositoryLinksOf(page), otherRef(ref));
}

/** The URLs a built page holds that name a line of a file (`#L…`) at `ref`, a branch the next commit moves, read as `otherRefsOf` reads them. */
export function lineAnchorsOf(ref, page) {
  return faultsAmong(repositoryLinksOf(page), lineAnchor(ref));
}

/**
 * The kind of what `path` names in `checkout`, as GitHub shows it: `folder`, `file` (a symbolic link included, which
 * GitHub shows as a file and never browses through), or `undefined` when the checkout holds nothing there in that exact
 * case. Each segment is percent-decoded and read in its folder's listing, so `..`, `.` and a decoded `/` name nothing.
 */
function kindOf(checkout, path) {
  let folder = checkout;
  for (const segment of path.split('/').filter(Boolean)) {
    let name;
    try {
      name = decodeURIComponent(segment);
    } catch {
      return undefined;
    }
    if (!lstatSync(folder).isDirectory() || !readdirSync(folder).includes(name)) return undefined;
    folder = join(folder, name);
  }
  return lstatSync(folder).isDirectory() ? 'folder' : 'file';
}

/** Whether a link at `ref` names a path `checkout` does not hold as its view shows one (`VIEWS`, `kindOf`). */
const absentPath = (checkout, ref) => ({ view, refPath }) => {
  if (!at(ref, refPath)) return false;
  const kind = kindOf(checkout, refPath.slice(ref.length));
  return kind === undefined || (VIEWS[view] !== undefined && kind !== VIEWS[view]);
};

/**
 * The URLs a built page holds that name, at `ref`, a path `checkout` does not hold as their view shows one (`VIEWS`),
 * read as `otherRefsOf` reads them. A link at a commit's SHA is not read: the checkout holds its line's branch alone.
 */
export function absentPathsOf(checkout, ref, page) {
  return faultsAmong(repositoryLinksOf(page), absentPath(checkout, ref));
}

/** The git checkout holding `dir`: the nearest folder, `dir` included, holding a `.git` (a folder, or a worktree's file). */
export function checkoutOf(dir) {
  for (let folder = dir; ; folder = dirname(folder)) {
    if (existsSync(join(folder, '.git'))) return folder;
    if (dirname(folder) === folder) throw new Error(`no git checkout holds \`${dir}\`: the site checks each link into the repository against the checkout it is built in`);
  }
}

/**
 * Astro integration: the build stops on a page holding a URL into the repository at another ref than `ref`
 * (`otherRefsOf`), naming a line at it (`lineAnchorsOf`), or naming a path `checkout` does not hold (`absentPathsOf`).
 * Each page is parsed once, for the three.
 */
export function linksAtRef(ref, checkout) {
  return {
    name: 'nestrs-links-at-ref',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const pages = pagesIn(fileURLToPath(dir)).map(([file, html]) => [file, repositoryLinksOf(html)]);
        const faultsOf = (faulty) => faultsIn(pages, (links) => faultsAmong(links, faulty));
        stopOn(
          [
            faultsOf(otherRef(ref)),
            `URL(s) name a file or a folder of the repository at another ref than \`${ref}\`, its line's branch, \`main\` for a build of one tree alone. \`rehypeRepository\` (docs/src/repository.mjs) puts there a link a page writes at \`HEAD\`, as a Markdown link or as HTML in an \`.mdx\` page. Whatever else writes one (a component, the config, a JSX expression, a frontmatter field) passes it, written at \`HEAD\`, through \`atRef\` (same file) with \`refOf(LINES)\` (docs/src/lines.mjs), once. The HTML of a \`.md\` page is not moved: write a Markdown link, or the page as \`.mdx\`.`,
          ],
          [
            faultsOf(lineAnchor(ref)),
            `URL(s) name a line of a file (\`#L…\`) at \`${ref}\`, which the next commit moves. A page links the file, or the line at a commit's full SHA (\`rehypeRepository\`, docs/src/repository.mjs).`,
          ],
          [
            faultsOf(absentPath(checkout, ref)),
            `URL(s) name a path at \`${ref}\` that this checkout does not hold as its view shows one: \`tree\` a folder, \`blob\`, \`raw\` and \`blame\` a file, \`commits\` either, each in its case. Link the path as the line's branch holds it (\`absentPathsOf\`, docs/src/repository.mjs).`,
          ],
        );
      },
    },
  };
}
