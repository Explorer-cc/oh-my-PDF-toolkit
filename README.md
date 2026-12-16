# oh my PDF toolkit

一个用 Rust 和 Slint 编写的本地 PDF 桌面工具。文件不上传，不需要浏览器。左侧可切换十二个工具，切换时保留当前会话的文件和参数，退出后不恢复。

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
| 统一页宽 | 默认以最宽页为准，等比放大较窄的页面。也可按最窄页缩小，或用毫米指定宽度。 |
| PDF 转曲 | 将 PDF 中的文字转为矢量轮廓。可批量处理，各文件分别另存，重名时自动加序号。 |

提取时，`5,2,5` 会按输入顺序保留重复页。等差公式中的 `n` 从 0 开始，只取文档内的正页码：`2n` 选偶数页，`4n+1` 选第 1、5、9、13…页。在整条规则前加 `!` 表示跳过匹配页，其余按原顺序另存。例如 `!4n+1` 会继续跳过第 17 页，`!1,5,9,13` 则只跳过列出的四页。没有可保存的页面时不生成文件。

「统一页宽」按旋转和裁切后看到的页宽计算。选好文件即可查看原页宽范围和预计缩放的页数。自定义宽度默认为 210 毫米（A4 短边），比目标宽的页面会缩小，比目标窄的会放大。每页高度按原比例变化，保留页序、文字和矢量图形，结果另存为新文件。

「PDF 密码」使用 AES-256 设置打开密码。密码区分大小写，首尾空格也算在内。移除密码时只验证输入的密码，不尝试其他密码或编码；部分旧 PDF 的非 ASCII 密码可能无法识别。忘记密码时，此工具不能恢复文件。

「Office 转 PDF」只在打开该面板时检测桌面版 Office。只装了 Word 或 PowerPoint 时，可转换对应的格式；两者都没装时，面板保持锁定并说明原因。安装后可重新检测。Windows 和 macOS 使用本机 Office，不调用在线服务；macOS 首次转换可能需要允许自动化控制。Linux 不开放此功能。其他工具不依赖 Office。

转换只使用本工具自己启动的后台实例，不改动已打开的文档。转换 PPT 或 PPTX 前请先退出 PowerPoint，否则该文件不会转换。带打开密码的文件请先在 Office 中另存为无密码副本。

“PDF 转曲”默认把 `样张.pdf` 另存为同目录下的 `样张_转曲.pdf`，也可以为整批文件选择一个保存目录。若文件已存在，新文件名从 `样张_转曲 (2).pdf` 开始编号。某个文件失败不影响其他文件。加密文件需先凭密码解密。

转曲后的文字不能再按原文搜索、复制或编辑。扫描图像和位图字形不会变成矢量图。缺字或字体替换可能改变字形，批注和表单可能合并到页面中，数字签名不会保留。请保留原件，印刷前核对转曲结果。

## 从源码运行

在项目根目录执行以下命令。开发机需要 Rust 工具链和 Python 3.9 或更高版本；Python 仅用于准备随程序分发的引擎。在 Windows 上构建还需要 Windows SDK 自带的 `rc.exe`，用于把程序图标嵌入可执行文件。

```sh
python scripts/bundle_qpdf.py --profile debug
python scripts/bundle_pdfium.py --profile debug
python scripts/bundle_ghostscript.py --profile debug
cargo run --locked
```

打包脚本会下载并校验引擎，离线准备可用 `--archive` 指定本地文件。qpdf 负责按页操作；拼版、空白页检测和 PDF 转图片按需加载 PDFium。只有点击“开始转曲”才会启动随包的 Ghostscript，不查找系统安装的 `gs`。Linux 下 qpdf 所需的许可文件见 [qpdf 打包脚本](scripts/bundle_qpdf.py)。

准备 [Ghostscript](scripts/bundle_ghostscript.py) 时，Windows x64 需要能从命令行调用 `7z` 或 `7zz`；Linux 和 macOS 需要 C/C++ 编译器、GNU make 等本机构建工具。对应的上游文件见 [Ghostscript 10.08.1](https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/tag/gs10081)。

准备好引擎后，运行 `cargo test --locked` 执行测试。构建发布程序时，三条打包命令都改用 `--profile release`，再运行 `cargo build --release --locked`。分发 `target/release/` 中的主程序和同目录的 `engine/`、`renderer/`、`ghostscript/`，保留各自的许可文件，并附上项目根目录的 `LICENSE`。用户无需安装 Python、7-Zip 或这些引擎。

目前已在 Windows x64 实机验证。macOS 和 Linux 的验收进度见 [TODO.md](TODO.md)；工具卡结构和开发约定见 [agents.md](agents.md)。

## 许可与源码

本工具采用 [GNU AGPL v3](LICENSE)，第三方组件保留各自的许可。对外提供二进制下载时，请在同一下载页免费提供该版本的完整对应源码、构建和打包脚本，以及所分发的 [Ghostscript 对应源码](https://github.com/ArtifexSoftware/ghostpdl-downloads/releases/download/gs10081/ghostscript-10.08.1.tar.xz)和任何修改。请保留版权、许可及无担保声明。
