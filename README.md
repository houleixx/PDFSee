# PDFSee

PDFSee 是一个免费开源的桌面 PDF 阅读器和页面工具，面向 macOS、Windows 和 Linux。应用使用 Electron、TypeScript 和 PDF.js，打开和处理文件时无需注册，文档保留在本机。

在 macOS 的「PDFSee」菜单或 Windows、Linux 的「文件 / File」菜单中，打开「语言」（英文界面为「Language」）可切换简体中文和英文。首次启动根据系统语言选择界面语言，手动选择后会记住偏好。切换时保留打开的文档和阅读位置。

在「视图 → 外观」（View → Appearance）可选择跟随系统、浅色或深色。默认跟随系统，手动选择后会记住偏好。PDF 页面按原始颜色显示。

## 功能

- **阅读 PDF**。可在同一窗口打开多个 PDF 标签页，切换时保留各自的阅读位置。选择或拖入本地文件，查看缩略图和目录，搜索和复制文字，跳页、缩放、旋转视图，或将当前页导出为 PNG。支持输入 PDF 打开密码。
- **合并 PDF**。调整文件顺序后合并，可保留或按文件生成书签，也可在开头插入可点击的目录页。单份 PDF 可以添加导航后另存。
- **打印 PDF**。macOS 在原生打印窗口的「PDFSee 排版」中设置缩放、自动旋转和每页份数。Windows 和 Linux 在 PDFSee 打印预览中调整排版，再选择系统打印机。
- **PDF 批注**。选择「高亮文字」后拖选文字，可在高亮旁的下拉菜单更换颜色，之后添加的高亮会沿用最后选择的颜色，或选择「添加便签」后点击页面并输入内容。点空白处确认便签内容。点击便签图标可查看、修改或删除，也可以拖动图标调整位置。「保存」更新当前文件，「另存为」生成一份带批注的副本。关闭有未保存改动的标签页或窗口时可选择如何处理。
- **在阅读器中编辑页面**。在左侧缩略图栏拖动页面排序，右键删除或在选中页的前后插入 PDF。也可以将 PDF、JPG、JPEG 或 PNG 从文件夹拖到缩略图之间，按插入线定位。每张图片按原始比例生成一页。阅读器工具栏的「撤销」用于页面改动和批注，支持 `⌘Z` / `Ctrl+Z`。改动可保存或另存为新文件。
- **拆分 PDF**。设置每份页数和可选的页码范围，输出到所选目录下的新文件夹。
- **提取和整理页面**。输入 `1-3, 5, 8-6` 可以选择正序和倒序范围。输入 `3,1,2` 可以重排页面。省略页码可删除相应页面，也可以旋转导出的页面。
- **图片转 PDF**。将 JPG、JPEG、PNG 按指定顺序转换，支持按图片尺寸、A4 或 Letter 生成各页。
- **PDF 转换**。选择全部页面，或输入 `2`、`1-3, 5` 等页码，可逐页导出 PNG、拼接长图、生成纯图 PDF、导出图片版 PPT，或提取已有文字为可编辑 Word。逐页 PNG 的文件名保留原页码。Word 不保留原排版、图片或表格结构，扫描件需要先做 OCR。这些输出均在本机完成，无需 LibreOffice。加密 PDF 可先在阅读器中解锁，再使用正在阅读的文档。
- **文档转 PDF**。支持 Word、Excel、PowerPoint、OpenDocument、RTF 和 TXT。转换需要本机安装 [LibreOffice](https://www.libreoffice.org/)，排版效果取决于 LibreOffice 和本机字体。

页面工具导出新文件，使用未加密的源 PDF。复制页面时，文档级书签和交互表单可能丢失，数字签名可能失效。macOS 阅读器会在本机自动识别可见的纯图片页面，识别后可拖选复制，无需修改源文件。PDF 内搜索和 Word 文字提取仍使用原有文字层。Windows 和 Linux 阅读器通过 PDF 原有文字层搜索和复制。

## 从源码运行

需要 Node.js 22.12 或更高版本及 npm。首次安装需要下载 npm 依赖和 Electron 运行时。

```sh
npm install
npm start
```

PDFSee 会在常见位置查找 LibreOffice。未找到时，macOS 和 Windows 的「文档转 PDF」可在你确认后下载并校验官方安装包。Linux 可通过系统软件包管理器安装 LibreOffice。安装完成后即可重试转换。也可以将 LibreOffice 加入 `PATH`，或配置 `PDFSEE_SOFFICE` 指向实际可执行文件。

安装后，可在系统的「打开方式」里选择 PDFSee 作为默认 PDF 阅读器。Linux 的 DEB、RPM 和 AppImage 版也可通过启动提示或「文件」→「设为默认 PDF 阅读器」请求系统设置。AppImage 会为当前用户注册应用菜单项，移动后可在新位置打开并再次使用菜单更新关联。macOS 上点击窗口的红色关闭按钮或按 `⌘W` 会退出应用，按 `⌘⇧W` 可单独关闭当前文档。

应用启动后在后台检查 GitHub Releases 的正式版本。发现新版本时可选择后台下载、稍后处理或忽略此版本。忽略后，该版本不再提示，更高版本仍会提示。下载进度显示在窗口底部状态栏。也可以用 macOS「PDFSee」菜单或 Windows、Linux「帮助」菜单中的「检查更新…」手动查询。macOS 会优先选用通用包，已签名且有写入权限的安装可在校验后自动替换并重启，否则可在打开的磁盘映像中手动安装。Windows 会打开 NSIS 安装程序。Linux 的 AppImage 版会下载并校验同架构的新包，关闭 PDFSee 后可手动换用。DEB 和 RPM 版会打开发布页，可下载同格式的新包。

## 测试与打包

```sh
npm test
```

测试覆盖页码解析、导出页顺序、旋转、合并、图片转 PDF，以及 PDF 转图片的页码选择、文件保存与取消清理。

- 在 macOS 执行 `npm run package:mac`，生成当前架构的 Developer ID 签名 DMG。打包需要 Python 3、Swift 和 macOS 磁盘映像工具。脚本使用 dmgbuild 创建与 PicSee 一致的 Finder 布局和 Retina 背景。可传入 `-- --arm64`、`-- --x64` 或 `-- --universal` 指定架构。
- 在 Windows 执行 `npm run package:win`，生成 x64 的 NSIS 安装程序 `PDFSee-windows-版本号.exe`。首次安装可在向导中选择安装目录，也可使用默认位置。
- 在 Linux 安装 `rpm` 打包工具后，执行 `npm run package:linux`（x64）或 `npm run package:linux:arm64`（ARM64），生成 AppImage、DEB 和 RPM。官网「下载 Linux 版」打开 GitHub Release，可按架构和格式选择附件。
  - x86-64 AppImage 文件名为 `PDFSee-linux-版本号-x86_64.AppImage`，ARM64 为 `PDFSee-linux-版本号-arm64.AppImage`。已安装的旧版 x86-64 AppImage 如果找不到更新包，可从官网手动下载新版。
  - AppImage 下载后需要赋予执行权限。例如 ARM64 执行 `chmod +x PDFSee-linux-0.5.0-arm64.AppImage`，再双击或从终端运行。
  - Ubuntu 和 Debian 可用 `sudo apt install ./文件名.deb`，Fedora 可用 `sudo dnf install ./文件名.rpm`。

打包产物输出到 `release/`。macOS 脚本默认使用钥匙串中与 PicSee 相同团队的 Developer ID Application 身份。使用其他团队时，可设置 `PDFSEE_MAC_TEAM_ID`。

公开分发时，使用同团队的 Apple 公证凭据。已有钥匙串配置时可运行 `PDFSEE_NOTARY_PROFILE=你的配置名 npm run package:mac`。也支持 PicSee 使用的 `APPLE_ID`、`APPLE_TEAM_ID` 和 `APPLE_APP_PASSWORD` 环境变量。公证完成后，脚本会装订票据并验证 Gatekeeper 状态。通用版安装包命名为 `PDFSee-macos-版本号.dmg`，同时支持 Apple Silicon 和 Intel；单架构版保留 `-arm64` 或 `-x64` 后缀。仅签名、尚未公证的产物额外带有 `-signed` 后缀。

## 项目结构

- `src/` 包含阅读器界面、搜索和工具交互。
- `desktop/` 包含 Electron 主进程、文件操作和文档处理任务。
- `assets/` 包含应用图标原图和打包资源。
- `test/` 包含 PDF 页面处理测试。

## 许可证

PDFSee 按 [MIT 许可证](LICENSE) 免费开源。第三方依赖继续适用各自的许可证。

阅读器基于 [PDF.js](https://mozilla.github.io/pdf.js/)，页面和图片处理使用 [pdf-lib](https://pdf-lib.js.org/)。页面工具的功能设计参考了 [PDFsam Basic](https://pdfsam.org/pdfsam-basic/) 和 [Stirling PDF](https://docs.stirlingpdf.com/Tools/Guides/Page-Operations/)。
