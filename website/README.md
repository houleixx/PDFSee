# PDFSee 网站

这是 PDFSee 项目的官方网站，部署在 Cloudflare Pages。

## 部署

网站目录 `website/` 直接作为 Cloudflare Pages 的构建输出目录。无需构建步骤。

中英文首页的macOS 和 Windows 按钮使用 GitHub Release 安装包直链，Linux 按钮展开「其他平台下载」，按 x64 和 ARM64 列出 AppImage、DEB 和 RPM。页面在首次绘制前判断平台，下载脚本再查询 GitHub 最新正式版本。查到对应安装包后会替换按钮地址，查询失败或缺少附件时继续使用 HTML 中的链接。GitHub Release 上传安装包后，发布流程将新地址写入默认分支，由 Cloudflare Pages 更新网站。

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
    styles-bc1e6800.css         # 样式表
    language-d8e2f1a3.js        # 语言检测脚本
    brand-mark-e2934915.png     # 品牌图标（导航和页脚）
    favicon-4236d9f1.png        # 96x96 图标
    social-preview-80a5182d.jpg # 社交分享预览图（1200x630）
    hero-app-preview-1158e04e.webp  # Hero 区域展示图（1200x1006）
    feature-read-pdf-5578ead3.webp  # 功能1：多标签阅读（1080x720）
    feature-annotate-pdf-02b06360.webp  # 功能2：彩色高亮与便签批注（1080x720）
    feature-merge-pdf-019e91a8.webp   # 功能3：合并 PDF（1080x729）
    feature-split-pdf-24a148d2.webp   # 功能4：拆分 PDF（1080x900）
    feature-extract-pages-468a6676.webp # 功能5：提取页面（1080x777）
    feature-export-pdf-15b1ca38.webp   # 功能6：从 PDF 导出（1080x720）
    feature-convert-pdf-4f926b9c.webp   # 功能7：生成 PDF（1080x729）
  robots.txt
  sitemap.xml
  _headers                      # Cloudflare 缓存头
  _redirects                    # 官网反馈跳转
```

## 产品截图

首屏和功能图来自 PDFSee 的实际浅色界面，使用专为网站生成的样本文档。社交分享图使用应用图标和阅读器截图。更新图片或样式时，请更换文件名中的内容哈希，并同步更新中英文首页的引用，避免 CDN 继续提供旧资源。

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
