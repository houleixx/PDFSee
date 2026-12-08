(() => {
  const links = [...document.querySelectorAll('[data-download]')];
  const preferred = document.documentElement.dataset.downloadPlatform;
  const primary = links.find(link => link.dataset.download === preferred);
  // Match keyboard navigation to the visual order set before first paint.
  if (primary) primary.parentElement.prepend(primary);

  const repository = 'houleixx/PDFSee';
  void fetch(`https://api.github.com/repos/${repository}/releases/latest`, {
    signal: AbortSignal.timeout(3500)
  }).then(async response => {
    if (!response.ok) return;
    const { tag_name: tag, draft, prerelease, assets } = await response.json();
    if (draft || prerelease || !/^v\d+\.\d+\.\d+$/.test(tag) || !Array.isArray(assets)) return;
    const version = tag.slice(1);
    const extensions = { macos: 'dmg', windows: 'exe', linux: 'AppImage' };
    for (const link of links) {
      const system = link.dataset.download;
      const name = `PDFSee-${system}-${version}.${extensions[system]}`;
      const downloadBase = `https://github.com/${repository}/releases/download/${tag}`;
      const names = [name];
      if (system === 'linux') names.unshift(`PDFSee-linux-${version}-x86_64.AppImage`);
      if (system === 'windows') names.unshift(`PDFSee-windows-${version}-arm64-x64.exe`);
      const available = names.find(candidate => assets.some(asset =>
        asset.name === candidate && asset.browser_download_url === `${downloadBase}/${candidate}`
      ));
      if (available) {
        link.href = system === 'linux' ? `https://github.com/${repository}/releases/tag/${tag}` : `${downloadBase}/${available}`;
      }
    }
  }).catch(() => {});
})();
