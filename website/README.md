# PDFSee 网站

这是 PDFSee 项目的官方网站，部署在 Cloudflare Pages。

## 部署

网站目录 `website/` 直接作为 Cloudflare Pages 的构建输出目录。无需构建步骤。

GitHub Actions 发布后，`scripts/update-website-downloads.cjs` 自动同步中英文首页中 8 个安装包的代理链接、文件大小和 SHA-256，并在同一提交生成 `website/updates/latest.json`。Cloudflare Pages 会自动部署该提交。

## 版本检查

PDFSee 优先请求静态文件 `GET /updates/latest.json`，缓存有效期为 5 分钟。清单包含正式版本号、各平台安装包文件名、上传状态、大小和 SHA-256。客户端按平台和架构选包，自行构造官网和 GitHub 下载地址，不接受清单指定的任意 URL。发布清单和安装包均通过官网分发，需保护官网部署权限。

清单请求失败、数据无效或缺少匹配的安装包时，客户端回退到 GitHub API。若已识别新版但无法取得可校验的安装包，则仍提供官方发布页。自定义仓库直接查询 GitHub。旧版客户端继续使用 `/updates/latest` 查询版本号。

## 下载代理

`_routes.json` 只将 `/updates/latest` 和 `/download/*` 发往 `_worker.js`。该函数仅接受 `GET` 和 `HEAD`，PDFSee 安装包使用 `/download/<含版本号的文件名>`，例如 `/download/PDFSee-macos-1.1.16.dmg`。代理从文件名解析版本，映射到 GitHub 的对应标签。不接受其他仓库、额外路径或查询参数。完整下载的边缘缓存有效期设为 30 天，实际保留时间取决于边缘节点。请勿替换已发布的同名文件。分段请求直接转发，不写入整包缓存。

官网普通点击优先下载代理文件，检查大小和 SHA-256 后再保存。代理连接超过 12 秒、传输超过 90 秒或校验失败时，浏览器转到原始 GitHub 链接，直连由浏览器接管。复制链接和禁用 JavaScript 时直接访问代理地址，自动回退需要 JavaScript。Linux 和统信 UOS 用户可在页面上选择架构和安装包格式。

应用内下载更新时，GitHub 和本站同时开始传输，先收到 512 KiB 的线路继续，另一条暂停并丢弃临时文件。若选中的线路失败，或在 8 秒内平均速度低于 128 KiB/s，备用线路可重新下载一次。原线路仍可用时会保留进度，优先使用先通过校验的文件。已失败或被限流的线路在本次更新中不再启用。桌面端的两条下载线路都校验大小和 SHA-256。

可在项目根目录运行 `node --test scripts/test-download-proxy.mjs` 检查路由、缓存和上游响应。静态预览服务器不执行 Worker，安装包的绝对链接指向正式官网。

## 问题反馈

应用顶部的「反馈」按钮和中英文首页页脚都打开 `https://pdfsee.pages.dev/feedback`。Cloudflare Pages 部署后，`_redirects` 将 `/feedback` 与 `/feedback/` 以 302 跳转到小红书反馈帖。以后更换帖子时，只需更新这两条网站规则。

## 目录结构

```
website/
  index.html                    # 中文首页
  en/
    index.html                  # 英文首页
  404.html                      # 404 页面（双语）
  favicon.ico                   # 桌面应用同款多尺寸图标
  assets/
    styles-*.css         # 样式表
    language-064eb197.js        # 语言检测脚本
    brand-mark-*.png            # 导航和页脚使用 32、64、128 像素图标，主屏幕使用 256 像素图标
    related-picsee-702c6ce4.png  # 相关产品图标
    download-3113f272.js        # 下载按钮排序
    motion-cc4a19d8.js          # 功能区首次进入视口时渐显
    social-preview-*.jpg        # 中英文社交分享图（1200×630）
    hero-app-preview-*.webp     # 中英文首页完整窗口截图（1994×1414，含 macOS 原生标题栏，无外侧留白，边框、圆角和阴影与功能图共用 CSS）
    feature-*.webp              # 八组功能截图，普通版 1188×792，高分屏版 2160×1440
  github-images/
    reader-window-framed.webp  # GitHub README 带边框截图
  _worker.js                    # 版本检查和 GitHub Releases 下载代理
  _routes.json                  # 函数路由
  robots.txt
  sitemap.xml
  _headers                      # Cloudflare 缓存头
  _redirects                    # 官网反馈跳转
```

## 产品截图

首屏和功能图来自 PDFSee 的实际浅色界面，使用专为网站生成的海岸图册样本文档。中英文页面各自使用对应语言的截图和社交分享图。

- 首屏截取完整窗口，保留 macOS 浅色原生标题栏和窗口控制按钮，去掉窗口外侧的系统阴影。若系统使用深色外观，需单独核对标题栏和应用内容均为浅色。社交分享图使用同一语言的首屏截图。
- 功能图仅截取应用内容区，保留侧边栏，不含系统标题栏。依次展示阅读、批注、合并、按书签拆分、转换、压缩、水印和骑缝章。普通版与高分屏版使用同一画面，分别写入 `src` 和 `srcset`。
- 文件名以语言代码、可选的 `-2x` 和 SHA-256 摘要的前八位结尾。更新图片或样式时，请更换文件名中的内容哈希，并同步更新中英文首页的引用，避免 CDN 继续提供旧资源。

### GitHub 文档截图

GitHub README 的实际应用截图通过 `https://pdfsee.pages.dev/github-images/` 引用，发布图片统一存放在 `github-images/`，与官网首页的 `assets/` 分开管理。保留 `../docs/images/` 中的历史原始截图；当前发布图使用中文首页实际阅读窗口截图（包含骑缝章入口），在原图之外合成透明圆角边框及轻微阴影，以适配 GitHub 桌面端和移动端。官网仍使用不含额外外框的原图，由 CSS 在不同屏幕尺寸下统一设置边框及阴影。更新中文首屏截图时，同步生成 `github-images/reader-window-framed.webp`，不要重绘应用界面。此目录采用固定文件名并在使用缓存前重新验证；如果 GitHub 图片代理仍显示旧图，可更换文件名并同步更新 README 的引用。

## 搜索与分享

修改功能介绍时，同步检查两种语言的标题、摘要、分享标签和 JSON-LD 中的 featureList、screenshot。页面的 canonical 和 hreflang 应与 sitemap.xml 中的网址一致。

## 本地预览

```bash
cd website
python3 -m http.server 8080
# 访问 http://localhost:8080
```

## 语言切换

网站支持中文和英文。语言检测顺序：
1. URL 参数 `?lang=zh-CN` 或 `?lang=en`
2. localStorage 保存的偏好
3. 浏览器语言设置

中文用户默认访问 `/`，英文用户自动跳转到 `/en/`。
