# PDFSee

PDFSee 是一款用 Rust 构建的开源桌面 PDF 工具，使用 PDFium 渲染，支持 macOS、Windows、Linux 和统信 UOS。文档在本机处理。

在同一台 Mac 上打开相同的测试 PDF 时，Rust 版比旧 Electron 版更快显示阅读窗口。

[PDFSee 官网](https://pdfsee.pages.dev/) · [下载最新版](https://github.com/houleixx/PDFSee/releases/latest) · [更新日志](CHANGELOG.md)

<picture>
  <img src="https://pdfsee.pages.dev/github-images/reader-window-framed.webp" alt="macOS 上的 PDFSee 完整窗口，标题栏显示 Coastal Atlas.pdf，左侧为含骑缝章的工具导航和页面缩略图">
</picture>

## 核心功能

- **阅读 PDF**：用标签页同时打开多份文档，通过缩放按钮旁的「阅读布局」切换单页连续、双页连续或双页连续（独立封面）。应用会记住上次选择的布局。也可以通过缩略图和书签跳页。支持文字搜索、选取和复制，扫描页可通过 OCR 识别文字。
- **设置与窗口**　点击左侧栏底部的齿轮，或按 macOS 的 `⌘ ,`、Windows 和 Linux 的 `Ctrl+,` 打开设置。点击缩略图切换浅色、深色或跟随系统。在“通用”中可关闭默认启用的“在同一窗口中打开 PDF”。有多个标签时，将文件名拖离标签栏后松开，或右键选择“移至新窗口”，即可在独立窗口中继续阅读和编辑。
- **切换工具**　拆分、提取、整理、水印、骑缝章、压缩和 PDF 转换会跟随阅读器当前标签。每个标签分别保留各工具的设置，关闭标签后清除。文件名旁的“×”只从当前工具移除 PDF，阅读器和其他工具保持原状。“重置”保留文件，恢复当前工具的默认设置。在整理页面中，确认重置会撤销最近连续的未保存整理操作。合并 PDF 保留独立的文件列表。
- **全屏放映**：点击阅读器工具栏的放映按钮或按 `Shift + F5` 从当前页开始，按 `F5` 从首页开始。用左右方向键翻页，空格或单击页面前进，按 `Esc` 返回原阅读位置。翻页时页面会轻微横移并淡入淡出，动画时长为 160 毫秒。移动鼠标可显示底部控制栏，点击秒数选择间隔或输入自定义秒数（1 至 86400 秒），再点击播放按钮。可随时暂停或点击循环按钮开启轮播。应用会记住间隔和循环设置，每次进入放映时都从手动模式开始。
- **添加文字**　点击阅读工具栏的 `T`，再点击页面输入文字。浮动工具栏可调整字体、字号、粗体、斜体、颜色和对齐方式。拖动左侧圆点移动文本框，拖动右侧手柄调整宽度。点击“完成”后保存。重开文档后，双击 PDFSee 添加的文字即可继续编辑。此功能保留 PDF 原文。
- **批注和编辑**　支持文字高亮、区域高亮和便签。便签可修改、移动或删除。新增文字和批注均支持撤销、原位保存和另存为。
- **插入印章**　点击阅读器工具栏「添加文字」旁的印章图标，选择 PNG 或 JPG 图片，自动去除白底。普通印章和骑缝章均采用正片叠底，印色与纸面颜色混合，黑色文字仍清晰可见。印章直接出现在当前页，拖动章体移动，拖四角等比例缩放，拖动圆柄旋转时实时显示角度，接近直角或水平时自动吸附。按住 Shift 拖动可按 15° 步进，双击圆柄回正。拖动印章下方的「不透明度」滑杆调节浓淡（5% 至 100%）。点击空白处或按回车确认，按 Esc 取消。确认后按住印章即可再次移动，单击可重新调整，支持撤销、保存和另存为。用此版本插入的印章在保存并重新打开后仍可编辑。图片印章不具备数字签名验证功能，修改已签名的 PDF 可能导致原签名失效。
- **密码和水印**：设置、更改或移除 PDF 打开密码，在指定页面添加多行文字或 PNG、JPG 图片水印，支持实时预览和平铺。
- **骑缝章**　可一次拖入多张 PNG 或 JPG，默认去除白色背景。叠页预览中，点击印章选中，拖动定位，拖动四角等比例缩放。可添加、复制、删除印章，或沿页边均匀排列。每枚印章可独立设置宽度、垂直位置、内缩和不透明度，同一组共用盖章侧和页码范围。多枚印章或开启分组后可选自由、纵向或斜向排列。斜向可调方向及 1° 至 15° 的倾角，每枚印章可单独旋转。勾选“各组错位盖章”后，各组沿页边错开，组内切片保持对齐。叠页用于排版，超过 24 页时抽样展示页边。切换到「单页检查」可逐页查看所有印章的切片。选择至少两页，按原页序分片，预览后另存副本。长文档可按组盖章，末组只剩一页时自动调整最后两组，避免单页出现完整印章。图片盖章不具备数字签名验证功能，修改已签名的 PDF 可能导致原签名失效。
- **合并 PDF**　首次进入时自动加入正在阅读的 PDF。切换标签不会改变已有列表，可点“使用正在阅读的 PDF”追加当前文档。点击“移除全部”后列表保持为空。“重置”恢复添加顺序和默认合并设置，保留已设置的密码。合并使用磁盘上已保存的版本。拖动文件缩略图调整顺序，选中文件可翻页预览。在“合并设置”中可选择书签处理方式、生成目录。需要密码才能读取的源文件会单独列出。合并结果默认不加密，如需保护，请勾选“为合并后的 PDF 设置打开密码”，输入并确认新密码。
- **拆分 PDF**　点击页面右侧的剪刀设置或取消分割线，也可以按每份页数拆分，或按范围输出。比如输入 `1-3, 4-8` 会生成两份 PDF。选择“按书签”可按 PDF 内已有的一、二或三级书签拆分，默认一级。同页书签只拆一次，首个书签之前的页面单独导出为前言，勾选“合并前言”可将其并入第一章。文件按序号和书签标题命名。拆分结果保存在所选目录下的“原文件名-parts”文件夹中。
- **提取与整理页面**　点选缩略图或按住 Shift 连选页面，另存为新 PDF。整理时可拖动排序、旋转、删除或插入 PDF 和图片页，并支持撤销。
- **压缩 PDF**：在“页面工具”中选择“压缩 PDF”，可直接使用当前阅读的文档，或选择、拖入其他 PDF。移除后，点击“使用正在阅读的 PDF”即可重新指定源文件。压缩结果另存为副本。保留原图适合文字和线稿，均衡和更小文件会有损压缩部分图片，适合扫描件。已加密或已签名的文件暂不支持，文件未变小时不写入。
- **格式转换**：将 PDF 逐页转图、拼成长图，或导出为纯图 PDF、图片版 PPTX 和可编辑文字的 DOCX。也支持将多张图片或 Office 文档转为 PDF。
- **打印**：macOS 使用系统打印面板。Windows、Linux 和统信 UOS 支持奇偶页、逆序、缩略图选页、正反面预览、手动双面和多页合一。自动双面需打印机和驱动支持。可设置纸张、方向、自动旋转和缩放，或保存打印版 PDF。

## 下载安装

请从 [GitHub Releases](https://github.com/houleixx/PDFSee/releases/latest) 按系统选择安装包：

| 系统 | 安装包 |
| --- | --- |
| macOS | 通用 DMG，支持 Apple Silicon 和 Intel |
| Windows | 通用 EXE，自动适配 x64 或 ARM64 |
| Linux / 统信 UOS | 按 CPU 架构选择 DEB、RPM 或 AppImage。DEB 文件名里的 `amd64` 对应 `x86_64` |

安装后可在应用内检查更新，也可按需将 PDFSee 设置为默认 PDF 阅读器。下载更新时会核对安装包大小和 SHA-256。

PDF 输入须为普通文件。单个文件超过 2 GiB 时，应用会在读取前提示内存占用风险，可选择继续或取消。

Windows 版优先使用 Direct3D 12 硬件加速。如果初始化失败，PDFSee 会在独立进程中检测 OpenGL，检测通过后尝试使用 OpenGL。如检测失败、超过 5 秒或 OpenGL 初始化返回错误，程序会尝试使用系统提供的 Direct3D 12 软件渲染器。无需手动设置。启动日志位于 `%LOCALAPPDATA%\PDFSee\startup.log`。

## 本地运行

建议使用 Rust 1.89 或更新版本。下载与操作系统和 CPU 架构匹配的 [PDFium 7350](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F7350)，解压后通过 `PDFSEE_PDFIUM_PATH` 指定动态库的绝对路径。

macOS 需要 Xcode 命令行工具。Windows 使用 MSVC Rust 工具链。Linux 需要 X11 或 Wayland 桌面环境及 OpenGL。

先获取源码：

```sh
git clone https://github.com/houleixx/PDFSee.git
cd PDFSee
```

**macOS / Linux**

```sh
export PDFSEE_PDFIUM_PATH="/path/to/libpdfium.dylib" # Linux 使用 libpdfium.so
cargo run --locked
cargo run --locked -- "/path/to/sample.pdf"
```

**Windows PowerShell**

```powershell
$env:PDFSEE_PDFIUM_PATH = "C:\path\to\pdfium.dll"
cargo run --locked
cargo run --locked -- "C:\path\to\sample.pdf"
```

已配置 PDFium 后，可运行以下命令构建 Release 版和执行测试：

```sh
cargo build --locked --release
cargo test --locked -- --include-ignored
```

可用 `cargo run --locked -- --check-runtime "/path/to/sample.pdf"` 检查 PDFium 是否能加载并渲染样本。Release 构建产物位于 `target/release/`。

在 Windows 上分发程序时，请在目标架构的 Visual Studio 开发人员命令提示符中使用 `python scripts/package-desktop.py --format zip` 构建。打包脚本为 x64 和 ARM64 静态链接 MSVC 运行库，并检查 `pdfsee.exe` 和 `pdfium.dll` 的导入表。打包时还会通过 CMake 和 Ninja 从校验过的源码构建静态 Tesseract，下载并校验中英文模型。构建机需要 Visual Studio C++ 工具链、CMake 和 Ninja。直接运行 `cargo build --release` 不会启用这项打包配置。

单独测试骑缝章处理长文档的速度时，建议使用优化构建并关闭其他高负载任务。

```sh
cargo test --locked --release --bin pdfsee large_document_seal_workflow -- --ignored --nocapture --test-threads=1
```

测试会临时生成 100、500、1000 和 2001 页的 A4 文本 PDF，用三枚印章每 10 页分组盖章。导出后逐页回读全部 3601 页，核对页序、文字、尺寸、分组、10803 个印章切片和印章区域外的渲染结果。2001 页样本最后 11 页分为 9 页和 2 页两组，避免末组只有一页。

日志中的 `open_ms` 包括读取页面尺寸，`first_ms` 是首次生成预览所用时间，`drag_p95_ms` 是连续拖动 120 帧的第 95 百分位耗时，包含界面布局和绘制指令生成，不含 GPU 显示。`total_export_ms` 包括盖章和保存，不含样本生成和回读检查。

在 Windows 上按 `Ctrl+P` 后，可在预览旁直接选择打印机。需要驱动的特殊设置时，点击「打印机属性」或「使用系统对话框打印」。奇偶页按原文第 1 页起算，先筛选再逆序。「打印份数」控制文档副本数，「重复同一页」把同一页排在同一个纸面上。保存打印版 PDF 只保存一份排版结果。

手动双面时，先用两页试印以确认进纸方向。等正面全部出纸后，按打印机标识重新放纸，核对背面顺序再继续。若最后一张背面留白，请先取出该张。Linux 和统信 UOS 使用 CUPS，自动双面和纸张规格取决于所选队列。

Office 文档转 PDF 需要本机安装 LibreOffice。扫描页文字识别（OCR）在本机完成。

- Windows 安装版和 ZIP、Linux / 统信 UOS 的 DEB、AppImage 和 tar.gz 内置 Tesseract、简体中文和英文模型，解压或安装后即可离线使用。
- Linux 的 RPM 将 OCR 引擎和中英文语言包列为推荐依赖。软件源提供对应包且包管理器启用推荐依赖时会自动安装。离线安装或软件源缺包时，可选用同架构的 AppImage。
- macOS 默认使用系统 Vision。

## 历史版本

如需使用此前的 Electron 版，可前往 [0.5.1 发布页](https://github.com/houleixx/PDFSee/releases/tag/v0.5.1) 下载。

## 许可证

本项目使用 [MIT 许可证](LICENSE)。第三方资源的许可证随源码保留。
