// The redirect table of nestrs.dev (redirects.json), one entry per route a release served and that moved. One shell
// builds every line, and `main`'s `nestrs docs` compiles the table in and follows it as a browser does, so each side is
// written as `pageIds` shapes a page's route (pages.mjs), or the build is refused (`main`'s
// .claude/decisions/docs-page-is-its-path.md); a destination no file stands at stops the build in `linksUnderBase`
// (base.mjs). This file imports Node alone.
import { underLine } from './lines.mjs';

const ROUTE = /^\/(?:[a-z0-9-]+\/)*$/;

/**
 * The redirects `table` holds, as given. It throws on the first entry at fault, in the table's order: one that is not
 * route to route (`ROUTE`, each side `/like/this/`), then one naming a route under a line's name on either side
 * (`underLine`, lines.mjs). The shape is read first, so `underLine` is asked of a route alone.
 */
export function redirectsIn(table) {
  for (const [from, to] of Object.entries(table)) {
    if (!ROUTE.test(from) || typeof to !== 'string' || !ROUTE.test(to)) {
      throw new Error(
        `src/redirects.json: \`${from}\` to ${JSON.stringify(to)} is not a redirect between two routes of the site, each written \`/like/this/\` in lowercase ASCII letters, digits and \`-\` — \`main\`'s \`nestrs docs\` follows this table offline`,
      );
    }
    if (underLine(from) || underLine(to)) {
      throw new Error(
        `src/redirects.json: \`${from}\` to \`${to}\` names a route under a line's name, where the site serves that line and \`main\`'s \`nestrs docs\` reads the line's own page — a redirect is written as its own line serves it, with no line's name`,
      );
    }
  }
  return table;
}
