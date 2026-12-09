// A page of a line shows that line's code: a link to a file or a folder of the
// repository is written at `HEAD`, and this file puts it at the branch the
// build's pages are committed on, as base.mjs puts a site URL under the line's
// base (.claude/decisions/docs-line-per-branch.md, 2026-12-09).

import { moveUrls } from './base.mjs';

/** The repository's home, no view. */
export const REPOSITORY = 'https://github.com/YV17labs/NestRS';

/** The views GitHub browses a file or a folder in at a ref, `<view>/<ref>/<path>`: the closed list the rewrite moves and the checks read. */
const VIEWS = ['tree', 'blob'];

/** What a page writes where the ref goes: git's name for the commit checked out. */
const WRITTEN = 'HEAD';

/**
 * `url` at `ref` when it is a link into the repository written at `HEAD`, `${REPOSITORY}/<view>/HEAD` followed by
 * nothing, a `/`, a `?` or a `#`; as given otherwise, a non-string included. No other spelling is moved (another case,
 * `http:`, no scheme, a leading space). Called once, by whoever writes the URL.
 */
export function atRef(ref, url) {
  if (typeof url !== 'string') return url;
  for (const view of VIEWS) {
    const written = `${REPOSITORY}/${view}/${WRITTEN}`;
    if (!url.startsWith(written)) continue;
    const rest = url.slice(written.length);
    if (rest === '' || '/?#'.includes(rest[0])) return `${REPOSITORY}/${view}/${ref}${rest}`;
  }
  return url;
}

/** rehype: every link a page writes into the repository at `HEAD` (`atRef`), as the whole value of a listed attribute, goes to `ref`. */
export function rehypeRepository(ref) {
  return (tree) => {
    moveUrls(tree, (url) => atRef(ref, url));
  };
}
