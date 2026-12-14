# @astrojs/starlight

## A sidebar item carrying `slug` drops its other keys unsaid

- **Seen** — 0.43.2, `src/schemas/sidebar.ts` (shipped as
  `dist/schemas/sidebar.js`): `InternalSidebarLinkItemSchema` is a plain
  `z.object`, while `SidebarLinkItemSchema`, `ManualSidebarGroupSchema` and
  `AutoSidebarEntriesSchema`, the other options of `SidebarItemSchema`'s union,
  are strict. Any item carrying a string `slug` parses as a link to that page,
  and its other keys (`items`, `autogenerate`, `link`, a mistyped key) are
  stripped with no error; `dist/utils/navigation.js`' `configItemToEntry` then
  renders a link. The proof is two builds of `docs/src/build.test.mjs`: a row
  carrying `slug` beside `items`, and an item carrying `slug` beside
  `autogenerate` with `menuIn` taken off.
- **Effect** — none on a nestrs user. In this site's config, a group carrying
  `slug` renders as one link and its pages leave the menu, and a folder written
  beside a `slug` goes unlisted, with no error from Starlight.
- **Our side** — `menuIn` refuses a key beside an item's `slug` at config load,
  and `menuOn` refuses a row of the menu rendered as a link
  (`docs/src/menu.mjs`).
- **Canary** — the two builds above, "a build whose menu writes a slug on a
  group is refused, in menuOn's sentence" and "a build whose menu Starlight alone
  reads links the slug's page alone, where an item writes a folder beside its
  slug": each fails, in Starlight's words, the day the schema is strict.
- **Upstream** — not filed. Filing is the owner's; the proposal is to file it,
  with the text below, since not filing costs only that the canary stays the one
  notice.
- **When fixed** — delete the two builds. `menuIn`'s key refusal may go;
  `menuOn`'s row refusal stays, a row being a group and never a link.
- **Ticket** —

  > **A sidebar item with `slug` silently drops `items`, `autogenerate` and `link`**
  >
  > In `SidebarItemSchema`'s union, every option is a strict object but
  > `InternalSidebarLinkItemSchema`, which is a plain `z.object`
  > (`src/schemas/sidebar.ts`, 0.43.2). An item carrying a string `slug`
  > therefore parses as a link to that page, and any other key it carries is
  > dropped without an error:
  >
  > ```js
  > sidebar: [{ label: 'Reference', items: [
  >   { slug: 'a', autogenerate: { directory: 'b' } },
  > ] }]
  > ```
  >
  > renders one link to `a`, and the pages of `b` are in no menu; likewise
  > `{ label: 'Reference', slug: 'glossary', items: [...] }` renders a link to
  > `glossary`, its `items` ignored. Expected: the config error every other
  > sidebar shape gives for a key it does not recognise. `autogenerate`'s own
  > object and `badge`'s are not strict either, and would take the same change.
