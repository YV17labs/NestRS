// Whether the pages a versioned build rendered carry their line: the select and the banner `lines.mjs` resolves.
// Apart from `lines.mjs`, which `run.mjs` loads before `npm ci` (.github/workflows/docs.yml): reading a page takes
// the HTML parser `base.mjs` imports.
import { fileURLToPath } from 'node:url';
import { attributeOf, elementsOf, pagesIn, refreshes, wordsOf } from './base.mjs';

const SELECT = 'nestrs-line-select';
// The group Starlight's `Header.astro` hides below 50rem, which the select must stay out of.
const HIDDEN_GROUP = 'right-group';
const BANNER = 'data-line';

/**
 * What a page a versioned build rendered gets wrong in carrying its line: the select once, ahead of the header
 * group Starlight hides below 50rem, and the banner on every line but the latest release. A redirect carries neither.
 */
export function faultsOf(lines, html) {
  const elements = elementsOf(html);
  if (elements.some(refreshes)) return [];
  const faults = [];
  const selects = elements.flatMap((element, index) => (element.tagName === SELECT ? [index] : []));
  const group = elements.findIndex((element) => wordsOf(attributeOf(element, 'class')).includes(HIDDEN_GROUP));
  if (selects.length !== 1) faults.push(`the version select renders ${selects.length} times, not once`);
  if (group === -1) faults.push('no `right-group`, the header group Starlight hides below 50rem: the select is placed against it');
  else if (selects[0] > group) faults.push('the version select renders after the start of `right-group`, the header group Starlight hides below 50rem');
  const banners = elements.flatMap((element) => attributeOf(element, BANNER) ?? []);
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
            `${faults.length} fault(s) in how the pages of line \`${lines.line}\` carry it (docs/src/faults.mjs, \`faultsOf\`):\n${faults.join('\n')}`,
          );
        }
      },
    },
  };
}
