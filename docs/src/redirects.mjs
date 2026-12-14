// The redirect tables of nestrs.dev, redirects/<section>.json: one file per section, so two sections never meet in one
// file, and one entry per route a release served and that moved. One shell builds every line, and `main`'s `nestrs docs`
// compiles the tables in and follows them as a browser does, so each side is written as `pageIds` shapes a page's route
// (pages.mjs), or the build is refused (`main`'s .claude/decisions/docs-page-is-its-path.md); a destination no file
// stands at stops the build in `linksUnderBase` (base.mjs). This file imports Node alone.
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { underLine } from './lines.mjs';

const ROUTE = /^\/(?:[a-z0-9-]+\/)*$/;
const TABLE = /^([a-z0-9-]+)\.json$/;

/** The folder holding the tables, beside this file. */
export const TABLES = fileURLToPath(new URL('./redirects', import.meta.url));

const tableFile = (section) => `src/redirects/${section}.json`;

/** The table a redirect from `from` is written in, the one named for the route's first segment. */
export const tableOf = (from) => tableFile(from.split('/')[1]);

/**
 * The tables `folder` holds, `{ <section>: table }`, sections sorted; none for a folder that does not exist, which git
 * keeps no empty one of. A name starting with `.` is skipped; it throws on any other file not named `<section>.json`,
 * and on a file that does not parse, naming the file. `main`'s `nestrs docs` reads the same files as tables (`section`,
 * `main`'s crates/nest-rs-cli/src/docs.rs): the two change together.
 */
export function tablesIn(folder) {
  if (!existsSync(folder)) return {};
  const sections = [];
  for (const name of readdirSync(folder).sort()) {
    if (name.startsWith('.')) continue;
    const section = TABLE.exec(name)?.[1];
    if (section === undefined) {
      throw new Error(
        `src/redirects/${name}: a redirect table is named \`<section>.json\`, the first segment of the routes it moves, in lowercase ASCII letters, digits and \`-\``,
      );
    }
    sections.push(section);
  }
  // Sorted by section, never by file: `redis-queue.json` sorts ahead of `redis.json`, `-` ahead of `.`.
  const tables = {};
  for (const section of sections.sort()) {
    const name = `${section}.json`;
    try {
      tables[section] = JSON.parse(readFileSync(join(folder, name), 'utf8'));
    } catch (error) {
      throw new Error(`src/redirects/${name}: does not parse as JSON — ${error.message}`);
    }
  }
  return tables;
}

/**
 * The redirects `tables` hold, `{ <section>: table }`, joined into one new table in the sections' order. It throws on
 * the first entry at fault, per section then per entry: a table that is not an object; an entry that is not route to
 * route (`ROUTE`, each side `/like/this/`); one naming a route under a line's name on either side (`underLine`,
 * lines.mjs); a `from` that is not under `/<section>/`, so `/` in any table. The shape is read first, so `underLine`
 * is asked of a route alone. Then, once every table is joined, since a destination may be a later table's route, it
 * throws on the first entry whose `to` is a `from`: a redirect to itself, a chain or a loop.
 */
export function redirectsIn(tables) {
  const joined = {};
  for (const [section, table] of Object.entries(tables)) {
    const file = tableFile(section);
    if (table === null || typeof table !== 'object' || Array.isArray(table)) {
      throw new Error(`${file}: not an object of redirects, each \`"/old/route/": "/live/route/"\``);
    }
    for (const [from, to] of Object.entries(table)) {
      if (!ROUTE.test(from) || typeof to !== 'string' || !ROUTE.test(to)) {
        throw new Error(
          `${file}: \`${from}\` to ${JSON.stringify(to)} is not a redirect between two routes of the site, each written \`/like/this/\` in lowercase ASCII letters, digits and \`-\` — \`main\`'s \`nestrs docs\` follows these tables offline`,
        );
      }
      if (underLine(from) || underLine(to)) {
        throw new Error(
          `${file}: \`${from}\` to \`${to}\` names a route under a line's name, where the site serves that line and \`main\`'s \`nestrs docs\` reads the line's own page — a redirect is written as its own line serves it, with no line's name`,
        );
      }
      if (!from.startsWith(`/${section}/`)) {
        throw new Error(
          `${file}: \`${from}\` is not a route under \`/${section}/\` — a redirect is written in the table named for its old route's first segment, so two sections never meet in one file`,
        );
      }
      joined[from] = to;
    }
  }
  for (const [from, to] of Object.entries(joined)) {
    if (Object.hasOwn(joined, to)) {
      throw new Error(
        `${tableOf(from)}: \`${from}\` to \`${to}\` leads to a redirect, \`${to}\` to \`${joined[to]}\` in \`${tableOf(to)}\`: a redirect leads to a page, in one hop — write the route that page is served at now`,
      );
    }
  }
  return joined;
}
