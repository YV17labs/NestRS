// Astro puts `base` on its own routes and assets and leaves every URL an author
// writes alone: a line served under `/main/` would send each `/page/` link to
// the latest release's page. This file is where the site adds it.

/** `href` under `base` when it is root-absolute, as written otherwise. */
export function withBase(base, href) {
  if (typeof href !== 'string' || !href.startsWith('/') || href.startsWith('//')) return href;
  return base.replace(/\/$/, '') + href;
}

/** The redirects, each destination under `base`: Astro prefixes a redirect's route, never its target. */
export function redirectsUnder(base, redirects) {
  return Object.fromEntries(Object.entries(redirects).map(([from, to]) => [from, withBase(base, to)]));
}

/** rehype: a Markdown link, an element's `href` and the frontmatter's links (hero actions, `prev`, `next`) go under `base`. */
export function rehypeBase(base) {
  const visit = (node) => {
    if (node.type === 'element' && typeof node.properties?.href === 'string') {
      node.properties.href = withBase(base, node.properties.href);
    }
    if (node.type === 'mdxJsxFlowElement' || node.type === 'mdxJsxTextElement') {
      for (const attribute of node.attributes ?? []) {
        if (attribute.type === 'mdxJsxAttribute' && attribute.name === 'href') {
          attribute.value = withBase(base, attribute.value);
        }
      }
    }
    for (const child of node.children ?? []) visit(child);
  };
  return (tree, file) => {
    visit(tree);
    // starlight-links-validator reads these links off this frontmatter; `Hero.astro` and the route middleware render them under the base.
    const frontmatter = file?.data?.astro?.frontmatter;
    for (const action of frontmatter?.hero?.actions ?? []) {
      action.link = withBase(base, action.link);
    }
    for (const side of ['prev', 'next']) {
      const link = frontmatter?.[side];
      if (typeof link?.link === 'string') link.link = withBase(base, link.link);
    }
  };
}

/** Starlight renders a frontmatter `prev`/`next` link as written: the pagination's goes under `base`, read off the frontmatter so a neighbour Starlight derived is left alone. */
export function paginationUnder(base, pagination, data) {
  for (const side of ['prev', 'next']) {
    const link = data[side]?.link;
    if (typeof link === 'string' && pagination[side]) pagination[side].href = withBase(base, link);
  }
}
