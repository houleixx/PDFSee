(() => {
  const links = [...document.querySelectorAll('[data-download]')];
  const preferred = document.documentElement.dataset.downloadPlatform;
  const primary = links.find(link => link.dataset.download === preferred);
  if (primary) primary.parentElement.prepend(primary);

  const linux = links.find(link => link.dataset.download === 'linux');
  const packages = document.getElementById('linux-packages');
  const status = document.getElementById('download-status');
  const zh = document.documentElement.lang === 'zh-CN';
  const plainClick = e => !e.defaultPrevented && !e.ctrlKey && !e.metaKey && !e.shiftKey && !e.altKey && !e.button;
  linux.setAttribute('aria-controls', packages.id);
  linux.setAttribute('aria-expanded', 'false');
  linux.addEventListener('click', e => {
    if (!plainClick(e)) return;
    e.preventDefault();
    packages.hidden = !packages.hidden;
    linux.setAttribute('aria-expanded', String(!packages.hidden));
  });

  // Keep copy-link and modified clicks on the same proxy URL as normal downloads.
  if (!window.crypto?.subtle || !window.AbortController || location.protocol === 'file:') return;
  let busy = false;
  for (const link of document.querySelectorAll('a[data-sha256]')) {
    link.addEventListener('click', async e => {
      if (!plainClick(e) || !link.href.startsWith('https://pdfsee.pages.dev/download/')) return;
      e.preventDefault();
      if (busy) return;
      busy = true;
      const controller = new AbortController();
      let timeout = setTimeout(() => controller.abort(), 12000);
      status.textContent = zh ? '正在下载并校验安装包…' : 'Downloading and verifying…';
      try {
        const response = await fetch(link.href, {
          signal: controller.signal, redirect: 'error', credentials: 'omit',
        });
        const length = Number(link.dataset.bytes);
        const size = response.headers.get('Content-Length');
        if (response.status !== 200 || (size && Number(size) !== length)) throw new Error();
        clearTimeout(timeout);
        timeout = setTimeout(() => controller.abort(), 90000);
        const bytes = await response.arrayBuffer();
        if (bytes.byteLength !== length) throw new Error();
        const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
        if (Array.from(digest, b => b.toString(16).padStart(2, '0')).join('') !== link.dataset.sha256) {
          throw new Error();
        }
        const save = document.createElement('a');
        save.href = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }));
        save.download = link.pathname.split('/').pop();
        save.click();
        setTimeout(() => URL.revokeObjectURL(save.href), 60000);
        status.textContent = '';
      } catch {
        status.textContent = zh ? '已切换至 GitHub 直接下载。' : 'Switched to GitHub for download.';
        const filename = link.pathname.split('/').pop();
        const version = /^PDFSee-(?:macos|windows|linux)-(\d+\.\d+\.\d+)[.-]/.exec(filename);
        const base = 'https://github.com/houleixx/PDFSee/releases';
        location.assign(version ? `${base}/download/v${version[1]}/${filename}` : base + '/latest');
      } finally {
        clearTimeout(timeout);
        busy = false;
      }
    });
  }
})();
