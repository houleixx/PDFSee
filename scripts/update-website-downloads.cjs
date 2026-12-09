const { readFileSync, writeFileSync } = require('node:fs');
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
if (release.draft || release.prerelease) {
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
const macos = `PDFSee-macos-${version}.dmg`;
const windows = `PDFSee-windows-${version}-arm64-x64.exe`;
const uploaded = new Set(release.assets.filter(asset => asset.state === 'uploaded').map(asset => asset.name));
for (const name of [macos, windows, `PDFSee-linux-${version}-amd64.deb`, `PDFSee-linux-${version}-arm64.deb`]) {
  if (!uploaded.has(name)) throw new Error(`正式版本缺少安装包：${name}`);
}
const targets = {
  macos: `${base}/download/${tag}/${macos}`,
  windows: `${base}/download/${tag}/${windows}`,
  linux: `${base}/tag/${tag}`,
};

const pages = ['index.html', 'en/index.html'].map(name => {
  const path = join(process.cwd(), 'website', name);
  const html = readFileSync(path, 'utf8');
  const found = new Set();
  let newerLink = false;
  const updated = html.replace(/href="([^"]+)"(?=[^>]*\bdata-download="(macos|windows|linux)")/g,
    (match, url, platform) => {
      if (found.has(platform)) throw new Error(`${name} 有重复的 ${platform} 下载入口。`);
      found.add(platform);
      const prefix = platform === 'linux' ? `${base}/tag/` : `${base}/download/`;
      const current = url.startsWith(prefix) && stableTag.exec(url.slice(prefix.length).split('/')[0]);
      newerLink ||= Boolean(current && isNewer(current));
      return `href="${targets[platform]}"`;
    });
  if (found.size !== 3) throw new Error(`${name} 缺少平台下载入口。`);
  return { path, html, updated, newerLink };
});

if (pages.some(page => page.newerLink)) {
  console.log(`官网已有更新的下载版本，跳过 ${tag}。`);
} else {
  for (const { path, html, updated } of pages) {
    if (updated !== html) writeFileSync(path, updated);
  }
}
