super::enhance::studio::bind_studio!(SimulateState, Simulate);

use super::enhance::studio::Field;

fn fields() -> Vec<Field> {
    vec![
        Field::number("jitter", "倾斜上限 × 0.1°", 0, 20, 3),
        Field::number("border", "黑边宽度 ‰", 0, 50, 3),
        Field::number("paper", "纸张底色", 0, 120, 15),
        Field::number("grain", "噪点强度", 0, 90, 12),
        Field::number("blur", "模糊强度", 0, 20, 4),
        Field::number("shade", "边缘阴影", 0, 150, 35),
        Field::number("dpi", "输出 DPI", 36, 600, 150),
    ]
}
