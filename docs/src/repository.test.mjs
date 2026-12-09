import { test } from 'node:test';
import assert from 'node:assert/strict';
import { REPOSITORY, atRef, rehypeRepository } from './repository.mjs';

const R = REPOSITORY;

test('a link written at HEAD goes to the ref, whatever follows it', () => {
  assert.equal(atRef('release/7.x', `${R}/tree/HEAD/demo/apps/api`), `${R}/tree/release/7.x/demo/apps/api`);
  assert.equal(atRef('main', `${R}/blob/HEAD/changelog/7.0.md`), `${R}/blob/main/changelog/7.0.md`);
  for (const [written, served] of [
    [`${R}/tree/HEAD`, `${R}/tree/main`],
    [`${R}/tree/HEAD/`, `${R}/tree/main/`],
    [`${R}/tree/HEAD/demo/charts/demo#graceful-shutdown`, `${R}/tree/main/demo/charts/demo#graceful-shutdown`],
    [`${R}/tree/HEAD#readme`, `${R}/tree/main#readme`],
    [`${R}/blob/HEAD?plain=1`, `${R}/blob/main?plain=1`],
  ]) {
    assert.equal(atRef('main', written), served, written);
  }
});

test('any other URL is left as written, and no other spelling of a link at HEAD is moved', () => {
  for (const url of [
    R, `${R}/`, `${R}/tree/HEADS/x`, `${R}/tree/main/x`, `${R}/tree/head/x`, `${R}/edit/HEAD/docs/`, `${R}/issues/1`,
    'http://github.com/YV17labs/NestRS/tree/HEAD/x', 'https://github.com/yv17labs/nestrs/tree/HEAD/x',
    '//github.com/YV17labs/NestRS/tree/HEAD/x', ` ${R}/tree/HEAD/x`, '/tree/HEAD/x', '/x/', '#h', '', undefined, null,
  ]) {
    assert.equal(atRef('main', url), url, JSON.stringify(url));
  }
  const expression = { type: 'mdxJsxAttributeValueExpression' };
  assert.equal(atRef('main', expression), expression);
});

const a = (href) => ({ type: 'element', tagName: 'a', properties: { href }, children: [] });
const jsx = (href) => ({ type: 'mdxJsxFlowElement', name: 'X', attributes: [{ type: 'mdxJsxAttribute', name: 'href', value: href }], children: [] });

test('rehypeRepository puts every link of a page written at HEAD at the ref, on an element and on an MDX element', () => {
  const tree = { type: 'root', children: [a(`${R}/tree/HEAD/demo`), jsx(`${R}/blob/HEAD/README.md`), a('/x/'), a('https://crates.io/')] };
  rehypeRepository('release/7.x')(tree);
  assert.equal(tree.children[0].properties.href, `${R}/tree/release/7.x/demo`);
  assert.equal(tree.children[1].attributes[0].value, `${R}/blob/release/7.x/README.md`);
  assert.equal(tree.children[2].properties.href, '/x/');
  assert.equal(tree.children[3].properties.href, 'https://crates.io/');
});
