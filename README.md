# PDFSee

PDFSee 是用 Rust 编写的桌面 PDF 工具。本项目以 MIT 许可证发布。PPTX 的示例母版、布局和主题来自 PptxGenJS 4.0.1，其许可证保存在 `resources/ooxml`。界面图标、便签标记及适用的许可证位于 `resources/icons/`。

本目录是 PDFSee 桌面端的源码目录。官网位于 `website/`，既有版本记录见 `CHANGELOG.md`。

## 跨平台开发

默认入口是 `pdfsee`，目标为 macOS、Windows、Linux 和统信 UOS。当前共用版本支持多文档标签、独立页码和缩放、缩略图和 PDF 书签跳转。带文字层的页面可以查找、高亮匹配结果、拖选并复制文字，也可导出为 DOCX。查找可以逐处跳转和定位，使用 Cmd/Ctrl+G 查找下一处，按住 Shift 可反向查找。Windows 和 Linux 也支持 F3 和 Shift+F3。共用版还支持密码解锁、导出当前页 PNG，以及按页码提取、重排页面并另存为 PDF。导出页面时可选择顺时针旋转 0°、90°、180° 或 270°。提取和整理在后台执行，可在写入前取消。

共用版的「Edit」菜单支持添加、移动、修改或删除便签，支持文字高亮、区域高亮和删除高亮。可在「高亮颜色」选择并记住五种颜色之一，也可在「页面批注」中更改已有高亮的颜色。「Edit」菜单还可旋转或删除当前页，或在其后插入另一个普通 PDF。每个标签页可撤销最近 20 次编辑，并可原位保存或另存。原位保存会在替换前检查原文件的内容，检测到外部改动时可另存副本。关闭有未保存编辑的标签页或应用时，可以保存后关闭、放弃更改或继续编辑。

「Batch export」可按页码范围导出逐页 PNG、长图、纯图 PDF、图片版 PPTX 或文字版 DOCX。转换在后台运行，显示页数进度，在发布输出前可以取消。逐页 PNG 会在所选父目录下新建一个以文档命名的 `-pages` 文件夹。

「Office to PDF」可将 Word、Excel、PowerPoint、OpenDocument、RTF 和 TXT 转成 PDF。也可拖入这些文档开始转换。此功能需要本机 LibreOffice。未检测到时会显示官方下载入口，并保留已选文档供安装后重试。应用会查找常见安装目录和 `PATH`，也可用 `PDFSEE_SOFFICE` 指定 LibreOffice 可执行文件的完整路径。转换时使用独立的临时配置，可取消，源文件保持原样。

「Images to PDF」支持选取或拖入多张 PNG、JPEG，调整顺序，并按原始尺寸、A4 或美国 Letter 导出。共用版读取 JPEG 的 EXIF 方向，单张图片上限为 3200 万像素。转换在后台执行，可取消。在阅读器里插入图片时使用原始尺寸。

「Split PDF」按指定页码顺序和每份页数拆分当前文档，可处理倒序和重复页。拆分在后台执行，生成的分册会一起发布到所选父目录下的 `-parts` 文件夹，已有同名文件夹会保留。

「Merge PDFs」可调整输入顺序、为加密输入填写密码，并选择保留、丢弃或按文件组织书签。可用文件名或 PDF 标题生成可点击的目录页。合并会重定位指向原文页面的内部链接，共用阅读器可以点击这些链接跳页。阅读器也支持点击 PDF 内的 HTTP 和 HTTPS 链接，并用系统浏览器打开。

当前显示的扫描页如果没有文字层，共用版会在后台识别。macOS 默认使用系统 Vision，Windows、Linux 和统信 UOS 使用本机 Tesseract。识别完成后，可用「Select text」按词拖选和复制，也能用「Find」查找已识别页面中的文字。OCR 结果只用于当前阅读会话，不写入 PDF。Tesseract 优先使用已安装的简体中文和英语模型。设置 `PDFSEE_OCR_LANGS` 可指定 Tesseract 语言组合，`PDFSEE_TESSERACT` 可指定其可执行文件。在 macOS 设置任一变量也会切换到 Tesseract。[Tesseract 命令行和语言说明](https://tesseract-ocr.github.io/tessdoc/Command-Line-Usage.html)

「打印」支持选择页码、自动旋转、适配或填满、百分比缩放、每张纸重复 1–16 份，也可另存排版后的 PDF。macOS 从「文件 → 打印」或阅读器工具栏直接打开系统打印面板，在「PDFSee 排版」中调整布局并预览。Windows 在应用内设置排版，再通过系统打印对话框选择设备。Linux 和统信 UOS 通过 CUPS 提交，可从系统列表选择打印机，也可输入队列名或使用系统默认打印机。Linux DEB 推荐安装 CUPS 客户端。macOS 打印普通 PDF 时由系统按需渲染页面。加密 PDF、Windows 和 Linux 使用栅格打印，高质量模式最高 300 DPI，受限文档最高 150 DPI，禁止打印的 PDF 会被拒绝。[CUPS 打印选项](https://www.cups.org/doc/man-lp.html)

点击页面上的便签可查看内容，允许编辑时也可修改或删除。拖动便签松开后提交移动并支持撤销。

| 路径 | 职责 |
| --- | --- |
| `src/bin/pdfsee/main.rs` | 启动共用桌面应用 |
| `src/bin/pdfsee/reader.rs` | 使用 eframe 构建共用阅读界面和交互 |
| `src/bin/pdfsee/navigation.rs` | 缩略图和书签导航 |
| `src/bin/pdfsee/search.rs`、`src/bin/pdfsee/selection.rs` | 查找高亮和文字选择 |
| `src/bin/pdfsee/ocr.rs` | 扫描页识别、字词坐标和阅读缓存 |
| `src/print_layout.rs`、`src/bin/pdfsee/printing.rs` | 共用打印排版和跨平台提交 |
| `src/bin/pdfsee/editing.rs` | 批注和页面编辑对话框 |
| `src/bin/pdfsee/batch_export.rs` | 批量导出、进度和取消 |
| `src/bin/pdfsee/merge_pdf.rs` | 合并、目录和书签重定位 |
| `src/office.rs` | 共用 LibreOffice 查找、转换和进程管理 |
| `src/image_layout.rs`、`src/bin/pdfsee/image_convert.rs` | 共用纸张排版和图片转 PDF |
| `src/bin/pdfsee/pdf.rs` | 使用 PDFium 打开、渲染和提取 PDF 文字 |
| `src/ooxml.rs` | 共用的 DOCX 和 PPTX 生成代码 |
| `src/pages.rs` | 共用的页码范围解析 |
| `src/bin/pdfsee/platform/` | 平台集成，如 macOS 文件打开、Vision OCR 和安装更新 |

建议使用 Rust 1.89 或更新的工具链构建跨平台版。运行时需要与系统和 CPU 架构匹配的 [PDFium 7350 动态库](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F7350)。可将 `libpdfium.dylib`、`pdfium.dll` 或 `libpdfium.so` 放到相应平台的可执行文件旁，也可以用 `PDFSEE_PDFIUM_PATH` 指定动态库的完整路径。

```sh
cargo run --locked
cargo run --locked -- /path/to/first.pdf /path/to/second.pdf
cargo build --locked --release
```

工具栏的「默认 PDF 阅读器」用于按需设置文件关联。macOS 上请先安装应用包，Windows 上请运行 EXE 安装包，或将便携 ZIP 解压到保留程序的位置，再在系统设置中确认 .pdf 的关联。Linux 和统信 UOS 请使用带桌面入口的 DEB 包。

工具栏的「外观」菜单支持跟随系统、浅色和深色，并记住上次选择。共用版默认跟随系统语言，也可以在工具栏的「语言」菜单中选择简体中文或英文。启动时可用 `PDFSEE_LANGUAGE=zh-CN` 或 `PDFSEE_LANGUAGE=en` 覆盖。Linux 和统信 UOS 上可使用 Noto CJK 或文泉驿正黑显示中文。应用也可通过 Fontconfig 查找系统配置的简体中文字体。

阅读时可用滚轮或触控板连续滚动跨页，页码与缩略图随阅读位置更新。也可用 Page Up、Page Down、Home、End 翻页，Ctrl+Tab 切换标签页。Command+L（Windows 和 Linux 为 Ctrl+L）打开跳页对话框。

PDFSee 使用独立的应用设置保存语言、外观和高亮颜色。

macOS 的共用版 `.app` 支持从 Finder 的「打开方式」打开 PDF，已运行时会在当前实例中打开新标签页。macOS 桌面版构建需要 Xcode 命令行工具提供 Swift 编译器，Cargo 会为目标架构编译系统打印面板所用的助手。

Windows 使用 MSVC Rust 工具链。Linux 和统信 UOS 的桌面环境需提供 X11 或 Wayland 以及 OpenGL。文件选择和保存对话框可用 XDG Desktop Portal，桌面后端不可用时会尝试 Zenity。DEB 包推荐安装 Zenity 作为备用。统信 UOS 的发行版版本和 CPU 架构需要单独验收。发布目录位于 `target/release/`，当前构建命令生成可执行文件。

## 共用桌面版打包

在目标系统和架构上用 Python 3.7+ 运行打包脚本。它构建同一个 `pdfsee`，校验并捆绑固定版本的 PDFium 及许可证，测试包内运行库，再把安装包和 SHA-256 文件写入 `dist/`。

| 目标系统 | 命令 | 产物 |
| --- | --- | --- |
| macOS ARM64 / x64 | `python3 scripts/package-desktop.py` | 包含 `PDFSee.app` 的 ZIP，可用 `--format dmg` 生成镜像 |
| Windows ARM64 / x64 | `py -3 scripts/package-desktop.py --format exe` | 带安装向导、开始菜单快捷方式和 PDF 阅读器注册的 EXE。默认格式仍为便携 ZIP |
| Linux / 统信 UOS ARM64、x64 | `python3 scripts/package-desktop.py` | 便携 `tar.gz`，解包后运行 `pdfsee` |
| Debian 系 Linux / 统信 UOS ARM64、x64 | `python3 scripts/package-desktop.py --format deb` | 带应用菜单入口的 `.deb`，构建机需要 `dpkg-deb` 和 `readelf` |
| Linux ARM64、x64 | `python3 scripts/package-linux-formats.py dist/PDFSee-linux-<版本>-<DEB 架构>.deb` | 用同一份 DEB 内容生成 AppImage 和 RPM，构建机需要对应的原生架构、`rpmbuild`、`file`、`desktop-file-utils` 和 `squashfs-tools` |

安装包沿用 Electron 版的文件名顺序。以 1.0.0 为例，macOS 通用 DMG 为 `PDFSee-macos-1.0.0.dmg`，单架构 DMG 带 `-arm64` 或 `-x64` 后缀。Windows 双架构安装包为 `PDFSee-windows-1.0.0-arm64-x64.exe`，按系统架构自动安装原生版本。手动构建的单架构 x64 安装包为 `PDFSee-windows-1.0.0.exe`，单架构 ARM64 安装包带 `-arm64` 后缀。Linux DEB 使用 `PDFSee-linux-1.0.0-amd64.deb` 或 `PDFSee-linux-1.0.0-arm64.deb`。便携包也使用「PDFSee-平台-版本」顺序，单架构包带架构后缀。SHA-256 文件在对应包名后追加 `.sha256`。

打包时可通过 `PDFSEE_UPDATE_REPOSITORY=owner/repository` 配置共用版的公开 GitHub 发布仓库。应用启动时检查稳定版，也可从「关于」手动检查。使用 `v<主版本.次版本.修订号>` 发布标签。选择「下载并安装」后，应用会校验 SHA-256，并在开始安装前提示处理未保存的文档。Windows 会启动安装向导。macOS 会替换安装目录可写、且与更新包由同一开发团队签名的应用并重新启动，其他安装环境会打开 DMG。Linux 会启动 DEB 或 RPM 系统安装程序，AppImage 会替换当前镜像并重新启动。压缩归档可从发布页下载。检查和下载需要本机 `curl`。

在 macOS 构建机上，安装两个 macOS Rust 目标后，可用 `sh build-app.sh --release --universal` 生成 Apple Silicon 和 Intel 通用 ZIP，或用 `sh build-app.sh --dmg --universal` 生成通用 DMG。离线构建时，`--pdfium-archive` 指定本机架构的归档，`--pdfium-other-archive` 指定另一架构的归档。

DMG 通过 `scripts/dmg-settings.py` 设置 Finder 安装窗口，需要 Swift 和 dmgbuild。可以用 `PDFSEE_DMGBUILD` 指定现有的 dmgbuild。Windows EXE 需要 NSIS，可用 `PDFSEE_MAKENSIS` 指定 makensis 的路径。已有 Inno Setup 版的用户，首次改用 NSIS 安装包前需通过 Windows 设置卸载旧版。安装向导会注册 PDFSee 为可选的 PDF 阅读器，由用户在 Windows 设置中选择默认应用。

将同一版本的 ARM64 和 x64 便携 ZIP 及其 `.sha256` 文件放在同一目录后，可在 Windows 上用 Python 3.11 或更新版本执行 `py -3 scripts/package-desktop.py --windows-universal <目录>`，合成双架构安装包。

在能运行 x64 程序的 Windows ARM64 构建机上，可用 `--target x86_64-pc-windows-msvc` 生成 x64 便携包。构建前需在 Rust 中添加对应目标，并启用 MSVC x64 链接环境。

离线打包可传 `--pdfium-archive` 指定上游归档，也可用 `--smoke-pdf` 验证包内程序能打开并渲染样本。Linux 软件包根据实际二进制记录 glibc 最低版本，面向多个 UOS 版本时应使用最旧的目标系统构建并验收。共用版的 macOS 包默认临时签名，可用 `PDFSEE_CODESIGN_IDENTITY` 指定签名证书。使用 Tesseract 的平台需要本机 OCR 程序和语言数据。Office 转换需要本机 LibreOffice。

在 Debian 10 环境中生成的 x64 和 ARM64 DEB 均要求 glibc 2.28，并通过包安装、PDF 渲染和 X11 窗口测试。统信 UOS 上还需验证其桌面环境、文件对话框和打印服务。

运行 `sh build-app.sh --release` 或 `sh build-app.sh --dmg` 会生成 macOS 安装包，输出到 `dist/`。正式分发可用 `sh build-app.sh --dmg --universal --notarize`，并设置 `PDFSEE_CODESIGN_IDENTITY` 为 Developer ID Application 证书身份，以及 `PDFSEE_NOTARY_PROFILE`（本机钥匙串中的 notarytool 配置名）。也可使用 `APPLE_ID`、`APPLE_TEAM_ID` 和 `APPLE_APP_PASSWORD`。脚本依次签署 PDFium、打印助手、应用和 DMG，等待 Apple 接受公证，装订并验证票据，最后计算 SHA-256。

## 共用桌面版验收

用实际 PDFium 动态库验证打开、渲染和导出链路时，设置 `PDFSEE_PDFIUM_PATH` 后运行：

```sh
cargo test --locked --bin pdfsee -- --include-ignored
```

如需同时验证实际 Office 转换，把 `PDFSEE_OFFICE_SAMPLES` 指向包含 `sample.docx`、`sample.xlsx`、`sample.pptx` 和 `sample.txt` 的验收样本目录，并确保 LibreOffice 可启动。

可设置 `PDFSEE_OCR_SMOKE=1` 用同一测试命令验证实际 OCR。macOS 默认验证 Vision，其他平台需先安装 Tesseract 和英语语言数据。可再设置 `PDFSEE_OCR_CHINESE_SMOKE=1` 验证中文识别，使用 Tesseract 时也需安装简体中文模型。

## 发布与官网

在 GitHub Actions 的 **Build desktop installers** 工作流中可手动生成以下产物。推送与 `Cargo.toml` 一致的 `v<主版本.次版本.修订号>` 标签也会触发打包。工作流只上传 Actions Artifacts，正式发布时再将验收通过的产物附加到 GitHub Release 并核对官网链接。

| 目标 | Actions 产物 |
| --- | --- |
| macOS Apple Silicon 和 Intel | 一个通用 DMG，在 ARM64 runner 上用原生环境和 Rosetta 分别验证应用和打印助手 |
| Windows x64、ARM64 | 一份 NSIS 双架构安装程序和两份原生便携 ZIP。在两个 Windows runner 上安装同一份 EXE，核对安装文件架构并验证 PDF 渲染 |
| Linux / 统信 UOS x64、ARM64 | 各一份 DEB、便携 `tar.gz`、AppImage 和 RPM。在 Debian 10 容器内验证 glibc 限制和 PDF 渲染，再在 Ubuntu runner 验证 X11 窗口并从 DEB 内容生成 AppImage 和 RPM |

在 GitHub 仓库的 **Settings → Secrets and variables → Actions** 配置 Electron 版沿用的六个 Secrets，即 `MACOS_CERTIFICATE_BASE64`、`MACOS_CERTIFICATE_PASSWORD`、`KEYCHAIN_PASSWORD`、`APPLE_ID`、`APPLE_TEAM_ID`、`APPLE_APP_PASSWORD`。其中证书应为含私钥的 Developer ID Application PKCS#12，`APPLE_APP_PASSWORD` 为 App 专用密码。手动运行时勾选 `notarize_macos` 可走正式签名、公证、票据装订和 Gatekeeper 验证。标签构建默认走同一流程，缺少凭据时会明确失败。手动运行的默认 DMG 使用临时签名，供本地验收。

每个安装包都附带单独的 `.sha256` 文件。Linux AppImage 的 x64 文件沿用 `-x86_64.AppImage`，ARM64 文件为 `-arm64.AppImage`。DEB 的 glibc 基线由实际程序和 PDFium 库共同决定，工作流要求最高为 2.28。统信 UOS 的桌面集成、文件选择器和实际打印仍需在目标系统验收。
