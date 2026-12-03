import { test } from 'node:test';
import assert from 'node:assert/strict';
import { llmsDetails } from './brand.mjs';

test('llms.txt names the architecture page of its own build', () => {
  assert.match(llmsDetails('/'), /: read \/architecture\/ first and follow it/);
  assert.match(llmsDetails('/main/'), /: read \/main\/architecture\/ first and follow it/);
});
