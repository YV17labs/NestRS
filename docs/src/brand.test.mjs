import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { homeFaultsOf, homeOfItsBuild, llmsDetails, socialImage, structuredData } from './brand.mjs';

test('llms.txt names the architecture page of its own build', () => {
  assert.match(llmsDetails('/'), /: read \/architecture\/ first and follow it/);
  assert.match(llmsDetails('/main/'), /: read \/main\/architecture\/ first and follow it/);
});

test('the social image is the one its own build serves', () => {
  assert.equal(socialImage('/', 'https://nestrs.dev'), 'https://nestrs.dev/social-preview.png');
  assert.equal(socialImage('/main/', 'https://nestrs.dev'), 'https://nestrs.dev/main/social-preview.png');
  assert.equal(socialImage('/main/', 'https://preview.example'), 'https://preview.example/main/social-preview.png');
});

test("the home's structured data names the home its own build serves", () => {
  for (const [base, site, home] of [
    ['/', 'https://nestrs.dev', 'https://nestrs.dev/'],
    ['/NestRS/', 'https://someone.github.io', 'https://someone.github.io/NestRS/'],
  ]) {
    const [website, application] = structuredData(base, site)['@graph'];
    assert.equal(website['@id'], `${home}#website`);
    assert.equal(website.url, home);
    assert.equal(application.url, home);
  }
});

const HOME = 'https://nestrs.dev/main/';
const home = ({ image = `${HOME}social-preview.png`, twitter = image, data = '' }) =>
  `<html><head>${image === null ? '' : `<meta property="og:image" content="${image}">`}<meta name="twitter:image" content="${twitter}">${
    data && `<script type="application/ld+json">${data}</script>`
  }</head><body></body></html>`;

test("the home names its own build's social image, a file that build wrote", () => {
  const written = (path) => path === 'social-preview.png';
  assert.deepEqual(homeFaultsOf(HOME, home({}), written), []);
  assert.deepEqual(homeFaultsOf(HOME, home({ image: 'https://nestrs.dev/social-preview.png' }), written), [
    "og:image, https://nestrs.dev/social-preview.png, is not under https://nestrs.dev/main/, this build's own URL",
  ]);
  assert.deepEqual(homeFaultsOf(HOME, home({ image: `${HOME}card.png` }), written), ['og:image names card.png, a file this build did not write']);
  assert.deepEqual(homeFaultsOf(HOME, home({ twitter: 'https://nestrs.dev/social-preview.png' }), written), [
    'twitter:image, https://nestrs.dev/social-preview.png, is not its og:image',
  ]);
  assert.deepEqual(homeFaultsOf(HOME, home({ image: null }), written), ['the home names no og:image']);
});

test('a build stops on a home that does not name its own build, a build of one tree included', () => {
  const dir = mkdtempSync(join(tmpdir(), 'nestrs-brand-'));
  try {
    const done = (base, site) => () => homeOfItsBuild(base, site).hooks['astro:build:done']({ dir: pathToFileURL(dir + '/') });
    writeFileSync(join(dir, 'index.html'), home({ image: 'https://someone.github.io/NestRS/social-preview.png' }));
    assert.throws(done('/NestRS/', 'https://someone.github.io'), {
      message: [
        "1 fault(s) in how the home names its own build, https://someone.github.io/NestRS/ (docs/src/brand.mjs, `homeFaultsOf`):",
        'og:image names social-preview.png, a file this build did not write',
      ].join('\n'),
    });
    writeFileSync(join(dir, 'social-preview.png'), '');
    assert.doesNotThrow(done('/NestRS/', 'https://someone.github.io'));
    assert.throws(done('/NestRS/', 'https://nestrs.dev'), /is not under https:\/\/nestrs\.dev\/NestRS\/, this build's own URL/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("the home's JSON-LD names the home its build serves, on a built page", () => {
  const written = () => true;
  const data = (base, site) => JSON.stringify(structuredData(base, site));
  assert.deepEqual(homeFaultsOf(HOME, home({ data: data('/main/', 'https://nestrs.dev') }), written), []);
  assert.deepEqual(homeFaultsOf(HOME, home({ data: data('/', 'https://nestrs.dev') }), written), [
    "the JSON-LD's WebSite @id, https://nestrs.dev/#website, is not under https://nestrs.dev/main/, this build's home",
    "the JSON-LD's WebSite url, https://nestrs.dev/, is not https://nestrs.dev/main/, this build's home",
    "the JSON-LD's SoftwareApplication url, https://nestrs.dev/, is not https://nestrs.dev/main/, this build's home",
  ]);
  const preview = 'https://preview.example/main/';
  const image = `${preview}social-preview.png`;
  assert.equal(homeFaultsOf(preview, home({ image, data: data('/main/', 'https://nestrs.dev') }), written).length, 3);
  assert.deepEqual(homeFaultsOf(HOME, home({ data: '{"@graph":' }), written), ['the JSON-LD does not parse']);
});
