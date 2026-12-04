import { test } from 'node:test';
import assert from 'node:assert/strict';
import { llmsDetails, socialImage } from './brand.mjs';

test('llms.txt names the architecture page of its own build', () => {
  assert.match(llmsDetails('/'), /: read \/architecture\/ first and follow it/);
  assert.match(llmsDetails('/main/'), /: read \/main\/architecture\/ first and follow it/);
});

test('the social image is the one its own build serves', () => {
  assert.equal(socialImage('/', 'https://nestrs.dev'), 'https://nestrs.dev/social-preview.png');
  assert.equal(socialImage('/main/', 'https://nestrs.dev'), 'https://nestrs.dev/main/social-preview.png');
});
