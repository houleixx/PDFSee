// Only serve this app’s release packages and stable version hint.
const packageName = /^\/download\/(PDFSee-(?:macos|windows|linux)-([0-9]+\.[0-9]+\.[0-9]+)(?:-[a-z0-9_-]+)?\.(?:dmg|exe|AppImage|rpm|deb|tar\.gz))$/;
const assetHosts = new Set(['release-assets.githubusercontent.com', 'objects.githubusercontent.com']);
const unavailable = () => new Response('Download unavailable', {
  status: 502, headers: { 'Cache-Control': 'no-store' },
});

async function download(request, url, tag, filename, ctx) {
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
  const origin = `https://github.com/houleixx/PDFSee/releases/download/${tag}/${filename}`;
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

async function latestVersion(url, ctx) {
  const cache = caches.default;
  const hit = await cache.match(url.href).catch(() => null);
  if (hit) return hit;
  const releases = `https://github.com/houleixx/PDFSee/releases`;
  const response = await fetch(releases + '/latest', {
    redirect: 'manual', headers: { 'User-Agent': 'PDFSee-Updates' }, cf: { cacheTtl: 0 },
  });
  const location = response.headers.get('Location') || '';
  const prefix = releases + '/tag/';
  const tag = location.slice(prefix.length);
  if (response.status !== 302 || !location.startsWith(prefix) ||
      !/^v(?:0|[1-9]\d{0,9})(?:\.(?:0|[1-9]\d{0,9})){2}$/.test(tag)) {
    return new Response(null, { status: 502, headers: { 'Cache-Control': 'no-store' } });
  }
  const result = Response.json({ tag_name: tag }, {
    headers: { 'Cache-Control': 'public, max-age=300' },
  });
  ctx.waitUntil(cache.put(url.href, result.clone()).catch(() => {}));
  return result;
}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname === '/updates/latest') {
      if (request.method !== 'GET') return new Response(null, { status: 405, headers: { Allow: 'GET' } });
      if (url.search) return new Response(null, { status: 404 });
      try {
        return await latestVersion(url, ctx);
      } catch {
        return new Response(null, { status: 502, headers: { 'Cache-Control': 'no-store' } });
      }
    }
    if (!url.pathname.startsWith('/download/')) return env.ASSETS.fetch(request);
    if (!['GET', 'HEAD'].includes(request.method)) {
      return new Response(null, { status: 405, headers: { Allow: 'GET, HEAD' } });
    }
    if (url.search) return new Response('Not found', { status: 404 });
    try {
      const pkg = packageName.exec(url.pathname);
      if (!pkg) return new Response('Not found', { status: 404 });
      const [, filename, version] = pkg;
      return await download(request, url, 'v' + version, filename, ctx);
    } catch {
      return unavailable();
    }
  },
};
