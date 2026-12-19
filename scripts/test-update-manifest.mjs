import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const website = new URL('../website/', import.meta.url);
const script = fileURLToPath(new URL('update-website-downloads.cjs', import.meta.url));
const original = JSON.parse(readFileSync(new URL('updates/latest.json', website)));

test('release sync updates both languages and the package manifest together', t => {
  const cwd = mkdtempSync(join(tmpdir(), 'pdfsee-manifest-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const pages = ['index.html', 'en/index.html'];
  const site = join(cwd, 'website');
  mkdirSync(join(site, 'en'), { recursive: true });
  for (const page of pages) copyFileSync(new URL(page, website), join(site, page));
  const sync = release => spawnSync(process.execPath, [script, 'houleixx/PDFSee', release.tag_name],
    { cwd, input: JSON.stringify(release), encoding: 'utf8' });
  const read = name => readFileSync(join(site, name), 'utf8');
  const next = JSON.parse(JSON.stringify(original).replaceAll(original.tag_name.slice(1), '999.1.0'));
  const result = sync({ ...next, body: 'ignored', assets: [...next.assets, { name: 'SHA256SUMS.txt' }] });
  assert.equal(result.status, 0, result.stderr);
  const manifest = JSON.parse(read('updates/latest.json'));
  assert.deepEqual(manifest, next);
  assert.equal(manifest.assets.length, 8);
  for (const { name, size, digest } of manifest.assets) {
    for (const page of pages) {
      assert.ok(read(page).includes('/download/' + name + '" data-bytes="' + size + '" data-sha256="' + digest.slice(7) + '"'));
    }
  }
  assert.equal(sync(original).status, 0);
  assert.notEqual(sync({ ...next, assets: next.assets.slice(1) }).status, 0);
  assert.notEqual(sync({ ...next, prerelease: true }).status, 0);
  next.assets[0].digest = 'invalid';
  assert.notEqual(sync(next).status, 0);
  assert.deepEqual(JSON.parse(read('updates/latest.json')), manifest);
});
