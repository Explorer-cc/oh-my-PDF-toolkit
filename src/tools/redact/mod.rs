super::enhance::studio::bind_studio!(RedactState, Redact);

use super::enhance::studio::Field;

fn fields() -> Vec<Field> {
    vec![
        Field::number("r", "遮挡颜色 · 红", 0, 255, 0),
        Field::number("g", "绿", 0, 255, 0),
        Field::number("b", "蓝", 0, 255, 0),
        Field::number("dpi", "输出 DPI", 36, 600, 150),
    ]
}
