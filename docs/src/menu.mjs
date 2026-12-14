// The menu of nestrs.dev as astro.config.mjs declares it: at most twelve groups, each a row of pages, never a group
// inside a group (docs/STYLE.md §H). What a folder autogenerates is read by no check here. This file imports nothing.

/** The most groups the menu holds. */
export const GROUPS_AT_MOST = 12;

const isObject = (value) => value !== null && typeof value === 'object';
const isGroup = (entry) => isObject(entry) && typeof entry.label === 'string' && Array.isArray(entry.items);

/**
 * The sidebar `groups`, as given. It throws on the first fault in the menu's order: a top-level entry that is not
 * `{ label: string, items: array }`; a label an earlier group took; a group holding a group. Then, after the walk, on
 * more than `GROUPS_AT_MOST` groups.
 */
export function menuIn(groups) {
  const labels = new Set();
  for (const [index, entry] of groups.entries()) {
    if (!isGroup(entry)) {
      throw new Error(
        `the menu's entry ${index + 1} is not a group: every row of the menu is \`{ label, items }\`, a section and its pages (docs/STYLE.md §H)`,
      );
    }
    const { label, items } = entry;
    if (labels.has(label)) throw new Error(`the menu holds two groups labelled \`${label}\`: a group is one row`);
    labels.add(label);
    const inner = items.find((item) => isObject(item) && 'items' in item);
    if (inner !== undefined) {
      throw new Error(
        `the menu's group \`${label}\` holds a group, \`${inner.label}\`: the menu is two levels, a group and its pages (docs/STYLE.md §H)`,
      );
    }
  }
  if (groups.length > GROUPS_AT_MOST) {
    throw new Error(
      `the menu holds ${groups.length} groups, and at most ${GROUPS_AT_MOST}: a page joins the group of what its reader does, never a group of its own (docs/STYLE.md §H)`,
    );
  }
  return groups;
}
