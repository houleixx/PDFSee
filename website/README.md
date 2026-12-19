# PDFSee 网站

这是 PDFSee 项目的官方网站，部署在 Cloudflare Pages。

## 部署

网站目录 `website/` 直接作为 Cloudflare Pages 的构建输出目录。无需构建步骤。

中英文首页的 macOS 和 Windows 按钮直接下载安装包。Linux 按钮在新标签页打开 GitHub Release 的附件列表，可选择带 `-x86_64` 或 `-arm64` 后缀的 AppImage，也可选择 DEB 或 RPM。GitHub Actions 公开发布并校验安装包后，会将中英文首页三个下载按钮同步到最新正式版本，并推送到默认分支。Cloudflare Pages 会自动部署该提交。

## 问题反馈

应用顶部的「反馈」按钮和中英文首页页脚都打开 `https://pdfsee.pages.dev/feedback`。Cloudflare Pages 部署后，`_redirects` 将 `/feedback` 与 `/feedback/` 以 302 跳转到小红书反馈帖。以后更换帖子时，只需更新这两条网站规则。

## 目录结构

```
website/
  index.html                    # 中文首页
  en/
    index.html                  # 英文首页
  404.html                      # 404 页面（双语）
  assets/
    styles-*.css         # 样式表
    language-064eb197.js        # 语言检测脚本
    brand-mark-e2934915.png     # 品牌图标（导航和页脚）
    related-picsee-702c6ce4.png  # 相关产品图标
    favicon-4236d9f1.png        # 96x96 图标
    download-343726d3.js        # 下载按钮排序
    motion-cc4a19d8.js          # 功能区首次进入视口时渐显
    social-preview-*.jpg        # 中英文社交分享图（1200×630）
    hero-app-preview-*.webp     # 中英文首页阅读器截图（1296×996）
    feature-*.webp              # 阅读、文字与批注、页面整理、转换、压缩和水印截图（1188×792）
  robots.txt
  sitemap.xml
  _headers                      # Cloudflare 缓存头
  _redirects                    # 官网反馈跳转
```

## 产品截图

首屏和功能图来自 PDFSee 的实际浅色界面，使用专为网站生成的样本文档。中英文页面各自使用对应语言的截图和社交分享图。文件名以语言代码和 SHA-256 摘要的前八位结尾。更新图片或样式时，请更换文件名中的内容哈希，并同步更新中英文首页的引用，避免 CDN 继续提供旧资源。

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
