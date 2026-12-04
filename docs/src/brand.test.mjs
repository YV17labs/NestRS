import { test } from 'node:test';
import assert from 'node:assert/strict';
import { llmsDetails, socialImage, structuredData } from './brand.mjs';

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
