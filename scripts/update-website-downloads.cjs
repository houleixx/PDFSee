const { readFileSync, writeFileSync } = require('node:fs');
const { join } = require('node:path');

const [tag, macos, windows, linux] = process.argv.slice(2);
const versionPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const version = tag?.startsWith('v') ? tag.slice(1) : '';
if (!versionPattern.test(version) ||
    ![`PDFSee-macos-${version}.dmg`, `PDFSee-macos-${version}-arm64.dmg`, `PDFSee-macos-${version}-x64.dmg`].includes(macos) ||
    windows !== `PDFSee-windows-${version}.exe` ||
    ![`PDFSee-linux-${version}-x86_64.AppImage`, `PDFSee-linux-${version}.AppImage`].includes(linux)) {
  throw new Error('发布版本与安装包文件名不匹配。');
}

const installers = { macos, windows, linux };

function isNewer(current) {
  const difference = current.split('.').map((part, index) => BigInt(part) - BigInt(version.split('.')[index]))
    .find(part => part !== 0n);
  return difference > 0n;
}

const releases = 'https://github.com/houleixx/PDFSee/releases';
const base = releases + '/download/';
const pages = ['index.html', 'en/index.html'].map(name => {
  const path = join(__dirname, '..', 'website', name);
  const html = readFileSync(path, 'utf8');
  const registered = [...html.matchAll(/href="([^"]+)" class="btn-primary" data-download="(macos|windows|linux)"/g)];
  if (registered.length !== 3 || new Set(registered.map(link => link[2])).size !== 3) {
    throw new Error(`无法识别 ${name} 的三个平台下载入口。`);
  }
  return { path, html, registered };
});
const hasNewerLinks = pages.some(({ registered }) => registered.some(([, url]) => {
  const prefix = [base, releases + '/tag/'].find(prefix => url.startsWith(prefix + 'v'));
  if (!prefix) return false;
  const current = url.slice(prefix.length + 1).split('/')[0];
  return versionPattern.test(current) && isNewer(current);
}));
if (!hasNewerLinks) {
  for (const { path, html, registered } of pages) {
    let updated = html;
    for (const [match, url, platform] of registered) {
      const target = platform === 'linux'
        ? `${releases}/tag/${tag}`
        : `${base}${tag}/${installers[platform]}`;
      updated = updated.replace(match, match.replace(url, target));
    }
    if (updated !== html) writeFileSync(path, updated);
  }
}
