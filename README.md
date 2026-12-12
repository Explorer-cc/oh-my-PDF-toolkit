# oh my PDF toolkit

一个用 Rust 和 Slint 编写的本地 PDF 桌面工具。文件不上传，不需要浏览器。左侧可切换十个工具，切换时保留当前会话的文件和参数，退出后不恢复。

| 工具 | 用途 |
| --- | --- |
| 合并 PDF | 可手动调整文件顺序、反转当前列表，或按文件名自然排序（如 `2.pdf` 排在 `10.pdf` 前）。每份文件可单独指定页码。 |
| 图片合并为PDF | 将 PNG、JPEG 合成一份 PDF，每张图片占一页。可按文件名自然排序（2 在 10 前）、反转当前顺序或逐张移动。 |
| 拆分 PDF | 按页码范围分别保存，例如 `1-3,4-6,8` 生成三份文件。 |
| 提取页面 | 输入页码或范围，或点击「奇数页」「偶数页」。保存前可核对命中的原页码和输出页数。 |
| 重排页面 | 为同一份 PDF 指定新的页序，每页恰好出现一次。 |
| 多页拼版 | 把页面排成网格。复制当前整张高清图，或将全部拼版另存为 PDF。 |
| 删除空白页 | 每屏预览 8 或 12 张待删除页面的缩略图，每张标明原页码。确认后另存保留页。RGB 白色阈值可调（0–255，默认 250）；白色面积达到 99% 即移除。少量文字或淡笔迹也可能达标。 |
| PDF 转图片 | 将每页可见的文字、图形和图片一起导出为 PNG。 |
| PDF 密码 | 给未加密的 PDF 设置打开密码，或用已知密码另存一份无密码的 PDF。两种操作都不覆盖原文件。 |
| Office 转 PDF | 用本机 Microsoft Word 转换 DOC、DOCX，用 Microsoft PowerPoint 转换 PPT、PPTX。每份文件单独另存为 PDF，不覆盖已有文件。 |

提取时，`5,2,5` 会按输入顺序保留重复页。等差公式中的 `n` 从 0 开始，只取文档内的正页码：`2n` 选偶数页，`4n+1` 选第 1、5、9、13…页。在整条规则前加 `!` 表示跳过匹配页，其余按原顺序另存。例如 `!4n+1` 会继续跳过第 17 页，`!1,5,9,13` 则只跳过列出的四页。没有可保存的页面时不生成文件。

「PDF 密码」使用 AES-256 设置打开密码。密码区分大小写，首尾空格也算在内。移除密码时只验证输入的密码，不尝试其他密码或编码；部分旧 PDF 的非 ASCII 密码可能无法识别。忘记密码时，此工具不能恢复文件。

「Office 转 PDF」只在打开该面板时检测桌面版 Office。只装了 Word 或 PowerPoint 时，可转换对应的格式；两者都没装时，面板保持锁定并说明原因。安装后可重新检测。Windows 和 macOS 使用本机 Office，不调用在线服务；macOS 首次转换可能需要允许自动化控制。Linux 不开放此功能。其他工具不依赖 Office。

转换只使用本工具自己启动的后台实例，不改动已打开的文档。转换 PPT 或 PPTX 前请先退出 PowerPoint，否则该文件不会转换。带打开密码的文件请先在 Office 中另存为无密码副本。

## 从源码运行

在项目根目录执行以下命令。开发机需要 Rust 工具链和 Python 3.9 或更高版本；Python 仅用于准备随程序分发的引擎。在 Windows 上构建还需要 Windows SDK 自带的 `rc.exe`，用于把程序图标嵌入可执行文件。

```sh
python scripts/bundle_qpdf.py --profile debug
python scripts/bundle_pdfium.py --profile debug
cargo run --locked
```

脚本按当前系统和架构下载并校验引擎。qpdf 负责按页操作；拼版、空白页检测和 PDF 转图片按需加载 PDFium。离线准备可使用两个脚本的 `--archive` 参数。Linux 打包所需的许可文件见 [qpdf 打包脚本](scripts/bundle_qpdf.py)。

准备好引擎后，运行 `cargo test --locked` 执行测试。构建发布程序时，两条打包命令都改用 `--profile release`，再运行 `cargo build --release --locked`。分发 `target/release/` 中的主程序和同目录的 `engine/`、`renderer/`，不要只复制可执行文件。用户无需安装 Python、qpdf 或 PDFium。

目前已在 Windows x64 实机验证。macOS 和 Linux 的验收进度见 [TODO.md](TODO.md)；工具卡结构和开发约定见 [agents.md](agents.md)。
