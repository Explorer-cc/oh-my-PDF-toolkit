pub(super) mod studio;
super::enhance::studio::bind_studio!(EnhanceState, Enhance);

use super::enhance::studio::Field;

fn fields() -> Vec<Field> {
    vec![
        Field::flag("gray", "转为灰度", false),
        Field::number("bw", "二值化 · 0 关", 0, 255, 0),
        Field::flag("sharp", "锐化边缘", false),
        Field::flag("invert", "反色", false),
        Field::number("bright", "亮度", -100, 100, 0),
        Field::number("contrast", "对比度", -100, 100, 0),
        Field::number("white", "漂白强度", 0, 100, 20),
        Field::flag("smooth", "去噪", false),
        Field::number("dpi", "输出 DPI", 36, 600, 150),
    ]
}
