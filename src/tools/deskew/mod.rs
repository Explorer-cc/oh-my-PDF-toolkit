super::enhance::studio::bind_studio!(DeskewState, Deskew);

use super::enhance::studio::Field;

fn fields() -> Vec<Field> {
    vec![
        Field::flag("auto", "逐页自动检测", true),
        Field::number("angle", "手动 × 0.1°", -100, 100, 0),
        Field::flag("trim", "裁边并居中", true),
        Field::flag("lines", "显示参考线", true),
        Field::number("dpi", "输出 DPI", 36, 600, 150),
    ]
}
