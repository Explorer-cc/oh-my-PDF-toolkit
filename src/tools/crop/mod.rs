super::enhance::studio::bind_studio!(CropState, Crop);

use super::enhance::studio::Field;

fn fields() -> Vec<Field> {
    vec![
        Field::flag("raster", "转图片后裁剪", false),
        Field::number("threshold", "白色阈值", 0, 255, 245),
        Field::choice(
            "fit",
            "输出",
            &["贴合内容", "四边留白", "保持原尺寸", "A4 纵向", "A4 横向"],
        ),
        Field::number("margin", "留白 mm", 0, 200, 5),
        Field::flag("manual", "全篇按下列数值裁剪", false),
        Field::number("left", "左 × 0.1 mm", 0, 50800, 0),
        Field::number("top", "上 × 0.1 mm", 0, 50800, 0),
        Field::number("right", "右 × 0.1 mm", 0, 50800, 0),
        Field::number("bottom", "下 × 0.1 mm", 0, 50800, 0),
        Field::number("dpi", "输出 DPI", 36, 600, 150),
    ]
}
