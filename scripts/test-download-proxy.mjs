import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import worker from '../website/_worker.js';

const base = 'https://pdfsee.pages.dev/download/';
const path = 'PDFSee-macos-1.1.16.dmg';
const invoke = (suffix, init, ctx) => worker.fetch(new Request(base + suffix, init), {}, ctx);

test('only versioned houleixx release paths are eligible', async t => {
  const routes = JSON.parse(readFileSync(new URL('../website/_routes.json', import.meta.url)));
  assert.deepEqual(routes, { version: 1, include: ['/download/*', '/updates/latest'], exclude: [] });
  const network = t.mock.method(globalThis, 'fetch', () => { throw new Error(); });
  for (const invalid of ['PicSee-0.2.115.dmg', 'other/PDFSee/releases/download/v1.1.16/' + path, 'PicSee/raw/main/file.dmg',
    path + '?query=1', path + '/extra/file/invalid', path.replace('1.1.16', 'bad%2Ftag'), 'PDFSee-macos.dmg', '']) {
    assert.equal((await invoke(invalid)).status, 404);
  }
  assert.equal((await invoke(path, { method: 'POST' })).status, 405);
  assert.equal(network.mock.callCount(), 0);
});

test('cache complete downloads only and restrict redirects', async t => {
  const stored = new Map();
  globalThis.caches = { default: {
    match: async key => stored.get(key)?.clone(),
    put: async (key, response) => stored.set(key, response),
  } };
  t.after(() => { delete globalThis.caches; });
  const ctx = { waitUntil: p => p };
  let host = 'release-assets.githubusercontent.com';
  const network = t.mock.method(globalThis, 'fetch', async (url, init) => {
    if (String(url).startsWith('https://github.com/')) {
      return Response.redirect('https://' + host + '/file');
    }
    const partial = init.headers.has('Range');
    return new Response(init.method === 'HEAD' ? null : 'data', { status: partial ? 206 : 200 });
  });
  const first = await invoke(path, {}, ctx);
  assert.equal(first.status, 200);
  assert.equal(await first.text(), 'data');
  assert.match(first.headers.get('cache-control'), /2592000/);
  assert.equal(network.mock.calls[0].arguments[0], 'https://github.com/houleixx/PDFSee/releases/download/v1.1.16/' + path);
  assert.equal(await (await invoke(path, {}, ctx)).text(), 'data');
  assert.equal(network.mock.callCount(), 2);
  const other = path.replace('1.1.16', '1.1.17');
  assert.equal((await invoke(other, { method: 'HEAD' }, ctx)).status, 200);
  assert.equal((await invoke(other, { headers: { Range: 'bytes=0-3' } }, ctx)).status, 206);
  assert.equal(stored.size, 1);
  host = 'example.org';
  assert.equal((await invoke(other, {}, ctx)).status, 502);
  assert.equal(network.mock.callCount(), 7);
});

test('only cache stable PDFSee version hints for five minutes', async t => {
  const stored = new Map();
  globalThis.caches = { default: {
    match: async key => stored.get(key)?.clone(),
    put: async (key, response) => stored.set(key, response),
  } };
  t.after(() => { delete globalThis.caches; });
  const check = (suffix = '', method = 'GET') => worker.fetch(
    new Request('https://pdfsee.pages.dev/updates/latest' + suffix, { method }), {}, { waitUntil: p => p });
  let target = 'https://github.com/houleixx/PDFSee/releases/tag/v1.1.16-beta';
  const network = t.mock.method(globalThis, 'fetch', async (url, init) => {
    assert.equal(url, 'https://github.com/houleixx/PDFSee/releases/latest');
    assert.equal(init.redirect, 'manual');
    return Response.redirect(target);
  });
  assert.equal((await check('?repo=other')).status, 404);
  assert.equal((await check('', 'POST')).status, 405);
  assert.equal(network.mock.callCount(), 0);
  assert.equal((await check()).status, 502);
  target = 'https://github.com/other/PDFSee/releases/tag/v1.1.16';
  assert.equal((await check()).status, 502);
  assert.equal(stored.size, 0);
  target = 'https://github.com/houleixx/PDFSee/releases/tag/v1.1.16';
  assert.equal((await check()).headers.get('Cache-Control'), 'public, max-age=300');
  assert.deepEqual(await (await check()).json(), { tag_name: 'v1.1.16' });
  assert.equal(network.mock.callCount(), 3);
});
