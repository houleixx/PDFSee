const { mkdirSync, readFileSync, writeFileSync } = require('node:fs');
const { join } = require('node:path');

const [repo, tag] = process.argv.slice(2);
const stableTag = /^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
if (!/^[\w.-]+\/[\w.-]+$/.test(repo ?? '') || !stableTag.test(tag ?? '')) {
  throw new Error('需要有效的 GitHub 仓库和正式版本标签。');
}
const segments = stableTag.exec(tag).slice(1).map(BigInt);
function isNewer(match) {
  const difference = match.slice(1).map((part, index) => BigInt(part) - segments[index])
    .find(value => value !== 0n);
  return difference > 0n;
}

const release = JSON.parse(readFileSync(0, 'utf8'));
if (release.draft !== false || release.prerelease !== false) {
  throw new Error(`${tag} 尚未公开为正式版本。`);
}
if (release.tag_name !== tag) {
  const latest = stableTag.exec(release.tag_name);
  if (!latest || !isNewer(latest)) throw new Error(`GitHub 尚未将 ${tag} 设为最新正式版本。`);
  console.log(`跳过 ${tag}，GitHub 最新公开版本是 ${release.tag_name}。`);
  process.exit(0);
}

const version = tag.slice(1);
const base = `https://github.com/${repo}/releases`;
const downloadBase = repo === 'houleixx/PDFSee' ? 'https://pdfsee.pages.dev/download' : `${base}/download/${tag}`;
const macos = `PDFSee-macos-${version}.dmg`;
const windows = `PDFSee-windows-${version}-arm64-x64.exe`;
const packages = {
  macos, windows,
  'amd64.deb': `PDFSee-linux-${version}-amd64.deb`,
  'arm64.deb': `PDFSee-linux-${version}-arm64.deb`,
  'x86_64.AppImage': `PDFSee-linux-${version}-x86_64.AppImage`,
  'arm64.AppImage': `PDFSee-linux-${version}-arm64.AppImage`,
  'x86_64.rpm': `PDFSee-linux-${version}-x86_64.rpm`,
  'aarch64.rpm': `PDFSee-linux-${version}-aarch64.rpm`,
};
const assets = [];
const targets = new Map([['linux', `href="${base}/tag/${tag}"`]]);
for (const [platform, name] of Object.entries(packages)) {
  const asset = release.assets.find(a => a.name === name && a.state === 'uploaded');
  const sha = /^sha256:([0-9a-f]{64})$/.exec(asset?.digest ?? '');
  if (!sha || !Number.isSafeInteger(asset.size) || asset.size <= 0 || asset.size > 256 * 1024 * 1024) {
    throw new Error(`正式版本缺少安装包或校验信息：${name}`);
  }
  assets.push({ name, state: asset.state, size: asset.size, digest: asset.digest });
  targets.set(platform, `href="${downloadBase}/${name}" data-bytes="${asset.size}" data-sha256="${sha[1]}"`);
}

const pages = ['index.html', 'en/index.html'].map(name => {
  const path = join(process.cwd(), 'website', name);
  const html = readFileSync(path, 'utf8');
  const found = new Set();
  let newerLink = false;
  const updated = html.replace(/href="([^"]+)"(?: data-bytes="\d+" data-sha256="[a-f0-9]+")?(?=[^>]*\bdata-(?:download|package)="([^"]+)")/g,
    (match, url, platform) => {
      if (!targets.has(platform)) throw new Error(`未知下载入口：${platform}`);
      if (found.has(platform)) throw new Error(`${name} 有重复的 ${platform} 下载入口。`);
      found.add(platform);
      const prefix = [`${base}/tag/`, `${base}/download/`, `${downloadBase}/`].find(p => url.startsWith(p));
      const suffix = prefix && url.slice(prefix.length);
      const version = suffix && /^PDFSee-(?:macos|windows|linux)-(\d+\.\d+\.\d+)[.-]/.exec(suffix);
      const current = suffix && stableTag.exec(version ? 'v' + version[1] : suffix.split('/')[0]);
      newerLink ||= Boolean(current && isNewer(current));
      return targets.get(platform);
    });
  if (found.size !== targets.size) throw new Error(`${name} 缺少平台下载入口。`);
  return { path, html, updated, newerLink };
});

if (pages.some(page => page.newerLink)) {
  console.log(`官网已有更新的下载版本，跳过 ${tag}。`);
} else {
  const manifest = { tag_name: tag, draft: false, prerelease: false, assets };
  const directory = join(process.cwd(), 'website', 'updates');
  mkdirSync(directory, { recursive: true });
  writeFileSync(join(directory, 'latest.json'), JSON.stringify(manifest, null, 2) + '\n');
  for (const { path, html, updated } of pages) {
    if (updated !== html) writeFileSync(path, updated);
  }
}
