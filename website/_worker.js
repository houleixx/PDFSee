// Only versioned GitHub release assets may use this origin. Never proxy HTML,
// cookies, authentication headers or arbitrary URLs. Resolve the one stable
// PicSee alias before looking up the versioned cache key.
const release = /^\/download\/(?:([A-Za-z0-9_-][A-Za-z0-9_.-]{0,99})\/)?([A-Za-z0-9_-][A-Za-z0-9_.+-]{0,127})\/([A-Za-z0-9_-][A-Za-z0-9_.+-]{0,254})$/;
// Derive the GitHub release tag from the package name, not a second URL segment.
const packageName = /^\/download\/((PDFSee|PicSee)-(?:macos-|windows-|linux-)?([0-9]+\.[0-9]+\.[0-9]+)(?:-[a-z0-9_-]+)?\.(?:dmg|exe|AppImage|rpm|deb|tar\.gz))$/;
const assetHosts = new Set(['release-assets.githubusercontent.com', 'objects.githubusercontent.com']);
const unavailable = () => new Response('Download unavailable', {
  status: 502, headers: { 'Cache-Control': 'no-store' },
});

async function download(request, url, repo, tag, filename, ctx) {
  const headers = new Headers({ 'User-Agent': 'PDFSee-Downloads' });
  for (const key of ['Range', 'If-Range']) {
    if (request.headers.has(key)) headers.set(key, request.headers.get(key));
  }
  const cacheable = request.method === 'GET' && !headers.has('Range');
  const cache = caches.default;
  if (cacheable) {
    const hit = await cache.match(url.href).catch(() => null);
    if (hit) {
      const cached = new Response(hit.body, hit);
      cached.headers.set('X-Download-Cache', 'HIT');
      return cached;
    }
  }

  const options = { method: request.method, redirect: 'manual', headers };
  const origin = `https://github.com/houleixx/${repo}/releases/download/${tag}/${filename}`;
  const redirect = await fetch(origin, options);
  if (redirect.status === 404) return new Response('Not found', { status: 404 });
  if (![301, 302, 303, 307, 308].includes(redirect.status)) return unavailable();
  const target = new URL(redirect.headers.get('Location'));
  if (target.protocol !== 'https:' || target.port || target.username || target.password ||
      !assetHosts.has(target.hostname)) return unavailable();

  const asset = await fetch(target, options);
  if (asset.status !== 200 && !(asset.status === 206 && headers.has('Range'))) return unavailable();
  const responseHeaders = new Headers({
    'Content-Type': 'application/octet-stream',
    'Content-Disposition': 'attachment; filename="' + filename + '"',
    'X-Content-Type-Options': 'nosniff',
    'Cache-Control': 'public, max-age=2592000',
  });
  for (const key of ['Content-Length', 'Content-Range', 'Accept-Ranges', 'ETag', 'Last-Modified']) {
    if (asset.headers.has(key)) responseHeaders.set(key, asset.headers.get(key));
  }
  const response = new Response(asset.body, { status: asset.status, headers: responseHeaders });
  if (cacheable && asset.status === 200) {
    ctx.waitUntil(cache.put(url.href, response.clone()).catch(() => {}));
    response.headers.set('X-Download-Cache', 'MISS');
  }
  return response;
}

const picSeeLatest = '/download/PicSee/latest/PicSee.dmg';

async function latestPicSee(request, url, ctx) {
  const redirect = await fetch('https://github.com/houleixx/PicSee/releases/latest/download/PicSee.dmg', {
    method: request.method, redirect: 'manual', headers: { 'User-Agent': 'PDFSee-Downloads' },
    cf: { cacheTtl: 0 },
  });
  const match = /^https:\/\/github\.com\/houleixx\/PicSee\/releases\/download\/(v[0-9]+\.[0-9]+\.[0-9]+)\/PicSee\.dmg$/
    .exec(redirect.headers.get('Location'));
  if (redirect.status !== 302 || !match) return unavailable();
  const filename = 'PicSee-' + match[1].slice(1) + '.dmg';
  url.pathname = '/download/' + filename;
  const asset = await download(request, url, 'PicSee', match[1], filename, ctx);
  const headers = new Headers(asset.headers);
  headers.set('Cache-Control', 'no-store');
  headers.set('Access-Control-Expose-Headers', 'Content-Disposition');
  headers.set('Access-Control-Allow-Origin', 'https://picsee.pages.dev');
  return new Response(asset.body, { status: asset.status, headers });
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (!url.pathname.startsWith('/download/')) return env.ASSETS.fetch(request);
    if (!['GET', 'HEAD'].includes(request.method)) {
      return new Response(null, { status: 405, headers: { Allow: 'GET, HEAD' } });
    }
    if (url.search) return new Response('Not found', { status: 404 });
    try {
      if (url.pathname === picSeeLatest) return await latestPicSee(request, url, ctx);
      const pkg = packageName.exec(url.pathname);
      if (pkg) {
        const [, filename, repo, version] = pkg;
        return await download(request, url, repo, 'v' + version, filename, ctx);
      }
      const match = release.exec(url.pathname);
      if (!match) return new Response('Not found', { status: 404 });
      const [, repo = 'PDFSee', tag, filename] = match;
      return await download(request, url, repo, tag, filename, ctx);
    } catch {
      return unavailable();
    }
  },
};
