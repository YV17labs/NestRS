// A static build's redirect is HTML's refresh pragma, which goes to its own URL: the request's fragment is dropped,
// where a 3xx carries it to a destination naming none (RFC 9110 §10.2.2). This file puts it back on every redirect
// page Astro writes (.claude/decisions/docs-line-per-branch.md, Permalinks).
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

/**
 * The script a redirect page to `to` carries: a request holding a fragment is sent to `to` with it, ahead of the
 * refresh, which still serves a request holding none and a reader running no script. `<` is escaped, so `to` closes
 * no element.
 */
export function fragmentForwarder(to) {
  return `<script>if(location.hash)location.replace(${JSON.stringify(to).replace(/</g, '\\u003c')}+location.hash)</script>`;
}

/** A redirect page with its forwarder to `to`: ahead of the `</body>` Astro closes it with, or at its end. */
export function withFragmentForwarder(page, to) {
  const at = page.lastIndexOf('</body>');
  return at === -1 ? page + fragmentForwarder(to) : page.slice(0, at) + fragmentForwarder(to) + page.slice(at);
}

/**
 * Astro integration: each redirect page a build wrote carries its forwarder. `redirects` is what Astro was given, route
 * to destination, the destination under the base. The build stops on an entry whose page it did not write.
 */
export function fragmentOnEveryRedirect(redirects) {
  return {
    name: 'nestrs-fragment-on-every-redirect',
    hooks: {
      'astro:build:done': ({ dir }) => {
        const root = fileURLToPath(dir);
        for (const [from, to] of Object.entries(redirects)) {
          const file = join(root, from, 'index.html');
          if (!existsSync(file)) {
            throw new Error(
              `the redirect from \`${from}\` has no page at \`${from.slice(1)}index.html\`: the build wrote none for its fragment forwarder to stand in (docs/src/fragments.mjs)`,
            );
          }
          writeFileSync(file, withFragmentForwarder(readFileSync(file, 'utf8'), to));
        }
      },
    },
  };
}
