import { fileURLToPath } from 'node:url';
import { defineConfig } from 'astro/config';
import { unified } from '@astrojs/markdown-remark';
import starlight from '@astrojs/starlight';
import starlightLlmsTxt from 'starlight-llms-txt';
import starlightLinksValidator from 'starlight-links-validator';
import mermaid from 'astro-mermaid';
import rehypeExternalLinks from 'rehype-external-links';
import REDIRECTS from './src/redirects.json' with { type: 'json' };
import { linksUnderBase, redirectsUnder, rehypeBase, withBase } from './src/base.mjs';
import { LINES, branchOf, underLine } from './src/lines.mjs';
import { lineOnEveryPage } from './src/faults.mjs';
import { DEFAULT_DESCRIPTION, homeOfItsBuild, llmsDetails, socialImage } from './src/brand.mjs';
import { permalinkOnEveryLlmsFile, permalinkOnEveryRoute, permalinksOf, routesIn } from './src/permalinks.mjs';
import { fragmentOnEveryRedirect } from './src/fragments.mjs';

// GitHub Pages: nestrs.dev (custom domain). One tree builds at ASTRO_BASE, default /; the Docs workflow builds each documented line under its own (src/lines.mjs).
const base = process.env.ASTRO_BASE || '/';
const site = process.env.ASTRO_SITE || 'https://nestrs.dev';

const defaultDescription = DEFAULT_DESCRIPTION;
const ogImage = socialImage(base, site);
const ogImageAlt = 'NestRS — The Rust framework for modular, scalable backends';

// The code palette, one rule in both themes: decorators carry the accent,
// keywords are cool, strings green, comments the quietest text. Written as
// TextMate themes so one declaration serves every fence Expressive Code renders
// — a per-page override would be the same decision spelled twice. Expressive
// Code adjusts each colour for contrast, so a theme takes literals, not CSS
// variables: each value is the custom.css token named beside it.
function codeTheme({ type, background, foreground, comment, string, keyword, attribute }) {
  return {
    name: `nestrs-${type}`,
    type,
    colors: {
      'editor.background': background,
      'editor.foreground': foreground,
    },
    // Four colours, and everything else is prose.
    //
    // The design's code cards ink exactly four things — an attribute, a keyword,
    // a string, a comment — and leave types, function names, variables, numbers
    // and punctuation at the body colour. A highlighter's instinct is to paint
    // all of those too, which is what made these cards look busy beside the
    // mockup. The scopes below were read off Shiki's own Rust grammar rather than
    // guessed, which is why they are narrow: `keyword.operator` covers `=`, `::`,
    // `.` and `->`, so the keyword rule names its branches instead of the root.
    tokenColors: [
      {
        scope: ['comment', 'punctuation.definition.comment'],
        settings: { foreground: comment, fontStyle: 'italic' },
      },
      {
        scope: ['string', 'string.quoted', 'constant.character', 'punctuation.definition.string'],
        settings: { foreground: string },
      },
      {
        // Grammars scope a bare word a string too — a shell argument, a YAML
        // value, a GraphQL enum — which inked whole command lines green. Only a
        // quoted literal is a string to the reader.
        scope: ['string.unquoted'],
        settings: { foreground },
      },
      {
        // A `console` session's prompts and output recede behind the command.
        scope: ['meta.output.shell-session', 'punctuation.separator.prompt.shell-session'],
        settings: { foreground: comment },
      },
      {
        scope: [
          'keyword.other',
          'keyword.control',
          'keyword.declaration',
          'storage.type',
          'storage.modifier',
        ],
        settings: { foreground: keyword },
      },
      {
        // The attribute, brackets and name together. The grammar gives the name
        // itself no scope of its own — it is only `meta.attribute` — so reaching
        // it means taking the wrapper, which also inks an attribute's arguments.
        // That is the closer of the two misses: a decorator whose name reads grey
        // is the thing the eye notices on these pages.
        scope: [
          'meta.attribute',
          'punctuation.definition.attribute',
          'punctuation.brackets.attribute',
          'entity.name.function.macro',
          'support.function.macro',
        ],
        settings: { foreground: attribute },
      },
    ],
  };
}

const codeThemes = [
  codeTheme({
    type: 'dark',
    background: '#1a191d', // --rs-card
    foreground: '#c9c4bb', // --rs-prose
    comment: '#7d786f', // --rs-text-3
    string: '#9fc490', // --rs-syn-str
    keyword: '#8ab4d8', // --rs-syn-kw
    attribute: '#ff6e5a', // --nestrs-accent
  }),
  codeTheme({
    type: 'light',
    background: '#ffffff', // --rs-card
    foreground: '#3c3a3f', // --rs-prose
    comment: '#7d786f', // --rs-text-3
    string: '#4a7c40', // --rs-syn-str
    keyword: '#2f6f9f', // --rs-syn-kw
    attribute: '#d64a34', // --nestrs-accent
  }),
];

// One shell builds every line, and `main`'s `nestrs docs` compiles this table
// in and follows it as a browser does, so each side is written as
// content.config.ts shapes a page's route; a
// destination no file stands at stops the build in `linksUnderBase`.
const ROUTE = /^\/(?:[a-z0-9-]+\/)*$/;
for (const [from, to] of Object.entries(REDIRECTS)) {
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

// One entry per moved/deleted/renamed page (audit §2.8.B). No 404 for a URL
// that ever shipped. The latest release adds its permalinks (src/permalinks.mjs).
const redirects = redirectsUnder(base, {
  ...REDIRECTS,
  ...permalinksOf(LINES, routesIn(fileURLToPath(new URL('./src/content/docs', import.meta.url))), REDIRECTS),
});

export default defineConfig({
  site,
  base,
  redirects,
  // GFM tables/strikethrough/task-lists must be enabled for .mdx. Since
  // @astrojs/mdx@7 the processor carries that — the top-level `markdown.gfm`
  // flag Astro 6 needed is deprecated and gone.
  markdown: {
    processor: unified({
      gfm: true,
      // External links open in a new tab (with rel="noopener noreferrer") so a
      // reader following e.g. the SeaORM link keeps the docs open. An internal
      // link goes under the base (`rehypeBase`, src/base.mjs).
      rehypePlugins: [
        [rehypeExternalLinks, { target: '_blank', rel: ['noopener', 'noreferrer'] }],
        [rehypeBase, base],
      ],
    }),
  },
  integrations: [
    mermaid(),
    starlight({
      title: 'NestRS',
      description: defaultDescription,
      routeMiddleware: './src/routeData.ts',
      head: [
        { tag: 'meta', attrs: { name: 'theme-color', content: '#121114' } },
        // The preconnects buy the font handshake back on the first paint.
        { tag: 'link', attrs: { rel: 'preconnect', href: 'https://fonts.googleapis.com' } },
        {
          tag: 'link',
          attrs: { rel: 'preconnect', href: 'https://fonts.gstatic.com', crossorigin: true },
        },
        {
          tag: 'link',
          attrs: {
            rel: 'stylesheet',
            href:
              'https://fonts.googleapis.com/css2?family=Schibsted+Grotesk:wght@400;500;600;700;800' +
              '&family=JetBrains+Mono:wght@400;500;600;700&display=swap',
          },
        },
        {
          tag: 'link',
          attrs: {
            rel: 'apple-touch-icon',
            href: withBase(base, '/apple-touch-icon.png'),
            sizes: '180x180',
          },
        },
        {
          tag: 'link',
          attrs: {
            rel: 'icon',
            type: 'image/png',
            href: withBase(base, '/apple-touch-icon.png'),
          },
        },
        { tag: 'meta', attrs: { property: 'og:image', content: ogImage } },
        { tag: 'meta', attrs: { property: 'og:image:width', content: '1280' } },
        { tag: 'meta', attrs: { property: 'og:image:height', content: '640' } },
        { tag: 'meta', attrs: { property: 'og:image:alt', content: ogImageAlt } },
        { tag: 'meta', attrs: { name: 'twitter:image', content: ogImage } },
        { tag: 'meta', attrs: { name: 'twitter:image:alt', content: ogImageAlt } },
      ],
      plugins: [
        starlightLinksValidator({ errorOnLocalLinks: false }),
        starlightLlmsTxt({
          projectName: 'NestRS',
          description:
            'The Rust framework for modular, scalable backends: declarative, multi-transport, boot-time wiring checks, scoped data access by composition.',
          details: llmsDetails(base),
          // The plugin's own default is `['index*']`; naming any value replaces
          // it, so the index has to be restated or it loses its lead position.
          promote: ['index*', 'architecture'],
        }),
      ],
      favicon: '/favicon.svg',
      social: [
        { icon: 'github', label: 'GitHub', href: 'https://github.com/YV17labs/NestRS' },
      ],
      expressiveCode: {
        themes: codeThemes,
        styleOverrides: {
          borderRadius: '12px',
          codePaddingBlock: '1.125rem',
          codePaddingInline: '1.375rem',
          borderColor: 'var(--nestrs-card-border)',
          codeBackground: 'var(--nestrs-code-bg)',
          codeFontFamily: 'var(--sl-font-mono)',
          uiFontFamily: 'var(--sl-font)',
          // Code is set at 13px on a 1.8 measure, and that has to be said here
          // rather than in `custom.css`: Expressive Code puts the text in a
          // `pre > code` it resets with `all: unset` and then sizes from
          // `--ec-codeFontSize`, so a rule on the `<pre>` never reaches the
          // lines. Left unsaid, the block inherited Starlight's 14px/1.75 —
          // wide enough to put a horizontal scrollbar under snippets that fit.
          codeFontSize: '0.8125rem',
          codeLineHeight: '1.8',
          // A code card is one surface with a header rule across it, not an
          // editor with a tab: the filename says which file, and a tab shape
          // would promise siblings the block does not have.
          // A marked line wears the accent wash and bar the landing's code cards
          // use, never Expressive Code's default blue.
          textMarkers: {
            markBackground: 'color-mix(in srgb, var(--nestrs-accent) 9%, transparent)',
            markBorderColor: 'var(--nestrs-accent)',
          },
          frames: {
            // The tab shape, squared off. `.title` is still Expressive Code's
            // editor tab — `overflow: hidden` and a radius of its own — and the
            // stylesheet strips its border and its padding to make it read as a
            // caption. Left rounded, that 12px arc was carved out of a box only
            // as tall as the text, so the first and last glyph of a filename
            // came out clipped: `crates/…/strategy.rs` lost the `c` and the
            // `rs`. Said here rather than in CSS because the tab is what the
            // frames plugin draws, and `borderRadius` is what it inherits from.
            // Unitless values are rejected for this key, hence `0px`.
            editorTabBorderRadius: '0px',
            editorBackground: 'var(--nestrs-code-bg)',
            terminalBackground: 'var(--nestrs-code-bg)',
            editorTabBarBackground: 'transparent',
            editorActiveTabBackground: 'transparent',
            editorActiveTabIndicatorTopColor: 'transparent',
            editorActiveTabIndicatorBottomColor: 'transparent',
            editorActiveTabBorderColor: 'transparent',
            editorTabBarBorderBottomColor: 'var(--nestrs-card-border)',
            terminalTitlebarBackground: 'transparent',
            terminalTitlebarBorderBottomColor: 'var(--nestrs-card-border)',
            terminalTitlebarDotsOpacity: '0',
            inlineButtonBorder: 'var(--nestrs-card-border)',
            frameBoxShadowCssValue: 'none',
          },
        },
      },
      customCss: ['./src/styles/custom.css'],
      components: {
        PageFrame: './src/components/PageFrame.astro',
        Hero: './src/components/Hero.astro',
        Footer: './src/components/Footer.astro',
        // The lockup's badge is a skewed plate with counter-skewed italic type
        // and a gradient-clipped wordmark. An `<img>` would render neither the
        // webfont nor the clip, so the brand is markup rather than a logo file.
        SiteTitle: './src/components/SiteTitle.astro',
        SocialIcons: './src/components/SocialIcons.astro',
        PageTitle: './src/components/PageTitle.astro',
        Sidebar: './src/components/Sidebar.astro',
      },
      editLink: {
        baseUrl: `https://github.com/YV17labs/NestRS/edit/${LINES ? branchOf(LINES.line) : 'main'}/docs/`,
      },
      lastUpdated: true,
      // Two levels, and never a third: a group names a section, its items are
      // that section's pages. The design's menu has that shape and ours had
      // four levels — an umbrella group holding only groups (`Transports`), the
      // section, the Basics / All options split, then the page. The split now
      // lives where it costs no level: the section index's "In this section"
      // list (STYLE.md §G), which is prose a reader is already inside.
      //
      // So a section is a top-level group here, and `autogenerate` fills it
      // from each page's frontmatter `sidebar.order` — a page added tomorrow
      // lands in its section without this file being touched. A group that
      // gathers more than one directory lists them in reading order; one whose
      // directory holds sub-directories (`security/`) lists its own pages by
      // slug, because autogenerating it would nest and that is the third level
      // again.
      sidebar: [
        {
          label: 'Start here',
          items: [
            { label: 'Introduction', slug: 'index' },
            { label: "What's new in 7.0", slug: 'whats-new' },
            { label: 'Why NestRS', slug: 'why' },
            { label: 'Why not axum?', slug: 'why-not-axum' },
            { label: 'Benchmarks', slug: 'benchmarks' },
            { label: 'Coming from NestJS', slug: 'coming-from-nestjs' },
            { label: 'What runs differently from NestJS', slug: 'coming-from-nestjs/what-runs-differently' },
            { label: 'Telemetry from @nestjs/observe', slug: 'coming-from-nestjs/observe' },
            { label: 'Getting started', slug: 'getting-started' },
            { label: 'The demo apps (Publish)', slug: 'publish' },
            { label: 'Semver policy', slug: 'semver' },
            // Last in the group a returning reader opens first: the page a
            // project follows to the next major, beside the orientation it no
            // longer needs, rather than under Reference, three screens down.
            { label: 'Upgrading from 6.x', slug: 'upgrading' },
          ],
        },
        { label: 'CLI', items: [{ autogenerate: { directory: 'cli' } }] },
        { label: 'Tutorial', items: [{ autogenerate: { directory: 'tutorial' } }] },
        {
          // `architecture` sits last, not first: it is the group's deep
          // reference — role tables, the five naming levels, the reserved
          // vocabulary — and putting it above the section's own Overview left
          // the overview reading as the second thing in its own section.
          label: 'Fundamentals',
          items: [
            { autogenerate: { directory: 'fundamentals' } },
            { label: 'Architecture and naming', slug: 'architecture' },
          ],
        },
        { label: 'Configuration', items: [{ autogenerate: { directory: 'configuration' } }] },
        {
          label: 'HTTP',
          items: [
            { autogenerate: { directory: 'http' } },
            { label: 'OpenAPI', slug: 'openapi' },
            { label: 'OpenAPI operations', slug: 'openapi/operations' },
            { label: 'OpenAPI configuration', slug: 'openapi/configuration' },
            { label: 'Typed TypeScript clients', slug: 'openapi/clients' },
          ],
        },
        { label: 'GraphQL', items: [{ autogenerate: { directory: 'graphql' } }] },
        { label: 'WebSockets', items: [{ autogenerate: { directory: 'websockets' } }] },
        { label: 'MCP', items: [{ autogenerate: { directory: 'mcp' } }] },
        {
          label: 'Data',
          items: [
            { autogenerate: { directory: 'database' } },
            { label: 'File storage', slug: 'storage' },
            { label: 'Uploads and downloads', slug: 'storage/transfers' },
          ],
        },
        {
          // The two recipes sit between the overview and the threat model: the
          // order a reader meets them in, and the reason this group is spelled
          // out rather than autogenerated.
          label: 'Security',
          items: [
            { label: 'Overview', slug: 'security' },
            { label: 'Add login + protect a route', slug: 'security/add-login' },
            { label: 'Multi-tenant SaaS in production', slug: 'security/multi-tenant-saas' },
            { label: 'Threat model', slug: 'security/threat-model' },
          ],
        },
        {
          label: 'Authentication',
          items: [{ autogenerate: { directory: 'security/authentication' } }],
        },
        {
          label: 'Authorization',
          items: [{ autogenerate: { directory: 'security/authorization' } }],
        },
        {
          label: 'Background work',
          items: [
            { autogenerate: { directory: 'queue' } },
            { label: 'Scheduling', slug: 'schedule' },
            { label: 'Running a tick', slug: 'schedule/ticks' },
            { label: 'Firing once across replicas', slug: 'schedule/once' },
            { label: 'Writing an occurrence lock', slug: 'schedule/writing-a-lock' },
            { label: 'Events', slug: 'events' },
            { label: 'Event dispatch', slug: 'events/dispatch' },
            { label: 'Event streams', slug: 'events/streams' },
          ],
        },
        { label: 'Testing', items: [{ autogenerate: { directory: 'testing' } }] },
        {
          label: 'Operations',
          items: [
            { autogenerate: { directory: 'opentelemetry' } },
            { label: 'Server-Timing', slug: 'server-timing' },
            { autogenerate: { directory: 'health' } },
            { label: 'Rate limiting', slug: 'rate-limiting' },
            { label: 'Rate-limit buckets', slug: 'rate-limiting/buckets' },
            { label: 'Writing a rate-limit store', slug: 'rate-limiting/writing-a-store' },
          ],
        },
        { label: 'Extending NestRS', items: [{ autogenerate: { directory: 'extending' } }] },
        {
          label: 'Reference',
          items: [
            { label: 'Packages', slug: 'packages' },
            { label: 'Decorator reference', slug: 'decorators' },
            { label: 'Glossary', slug: 'glossary' },
          ],
        },
      ],
    }),
    // Writers ahead of the checks, which read the files as served.
    fragmentOnEveryRedirect(redirects),
    permalinkOnEveryLlmsFile(LINES),
    // After Starlight, which writes the sitemap a page's `<link rel="sitemap">` names: the check reads the files written before it.
    linksUnderBase(base),
    lineOnEveryPage(LINES),
    permalinkOnEveryRoute(LINES),
    homeOfItsBuild(base, site),
  ],
});
