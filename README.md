# oh my PDF toolkit

一个用 Rust 和 Slint 编写的本地 PDF 桌面工具。文件不上传，不需要浏览器。左侧可切换八个工具，切换时保留当前会话的文件和参数，退出后不恢复。

| 工具 | 用途 |
| --- | --- |
| 合并 PDF | 调整文件顺序，为每份文件指定要合并的页码。 |
| 拆分 PDF | 按页码范围分别保存，例如 `1-3,4-6,8` 生成三份文件。 |
| 提取页面 | 按输入顺序另存选中的页面，允许重复选页。 |
| 重排页面 | 为同一份 PDF 指定新的页序，每页恰好出现一次。 |
| 多页拼版 | 把页面排成网格。复制当前整张高清图，或将全部拼版另存为 PDF。 |
| 删除空白页 | 移除白色面积达到 99% 的页面，报告移除的原始页码。少量文字或淡笔迹也可能达到阈值。 |
| 图片合并为 PDF | 将 PNG、JPEG 按指定顺序合成一份 PDF，每张图片占一页。 |
| PDF 转图片 | 将每页可见的文字、图形和图片一起导出为 PNG。 |

## 从源码运行

在项目根目录执行以下命令。开发机需要 Rust 工具链和 Python 3.9 或更高版本；Python 仅用于准备随程序分发的引擎。

```sh
python scripts/bundle_qpdf.py --profile debug
python scripts/bundle_pdfium.py --profile debug
cargo run --locked
```

脚本按当前系统和架构下载并校验引擎。qpdf 负责按页操作；拼版、空白页检测和 PDF 转图片按需加载 PDFium。离线准备可使用两个脚本的 `--archive` 参数。Linux 打包所需的许可文件见 [qpdf 打包脚本](scripts/bundle_qpdf.py)。

准备好引擎后，运行 `cargo test --locked` 执行测试。构建发布程序时，两条打包命令都改用 `--profile release`，再运行 `cargo build --release --locked`。分发 `target/release/` 中的主程序和同目录的 `engine/`、`renderer/`，不要只复制可执行文件。用户无需安装 Python、qpdf 或 PDFium。

目前已在 Windows x64 实机验证。macOS 和 Linux 的验收进度见 [TODO.md](TODO.md)；工具卡结构和开发约定见 [agents.md](agents.md)。
