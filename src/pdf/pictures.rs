use super::render::Document;
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage, RgbaImage};
use pdfium_render::prelude::*;
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    fs,
    hash::Hasher,
    io::{Cursor, Write},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir};

type Result<T> = std::result::Result<T, String>;
pub(crate) struct Picture {
    pub pages: Vec<usize>,
    pub width: u32,
    pub height: u32,
    thumb_size: (u32, u32),
    pub path: PathBuf,
}
impl Picture {
    pub fn thumb(&self) -> Option<RgbImage> {
        let (w, h) = self.thumb_size;
        let data = fs::read(self.path.with_extension("thumb")).ok()?;
        RgbImage::from_raw(w, h, data)
    }
}

pub(crate) struct Album {
    _cache: TempDir,
    pub items: Vec<Picture>,
    pub skipped: usize,
}
struct Scanner {
    album: Album,
    min: (u32, u32),
    seen: HashMap<u64, Vec<usize>>,
    dedup: bool,
    objects: usize,
}
impl Scanner {
    fn visit(&mut self, obj: PdfPageObject<'_>, page: usize, depth: usize) -> Result<()> {
        self.objects += 1;
        if depth > 32 || self.objects > 1_000_000 {
            return Err("嵌套对象过多，已停止提取".into());
        }
        if let Some(form) = obj.as_x_object_form_object() {
            for i in form.as_range() {
                self.visit(form.get(i).map_err(|e| e.to_string())?, page, depth + 1)?;
            }
        } else if let Some(image) = obj.as_image_object() {
            match decode(image, self.min) {
                Ok(Some((data, rgb, ext))) => self.store(page, data, rgb, ext)?,
                Ok(None) => (),
                Err(_) => self.album.skipped += 1,
            }
        }
        Ok(())
    }
    fn store(&mut self, page: usize, data: Vec<u8>, rgb: DynamicImage, ext: &str) -> Result<()> {
        let mut hash = DefaultHasher::new();
        hash.write(&data);
        let indices = self.seen.entry(hash.finish()).or_default();
        if self.dedup {
            for &index in indices.iter() {
                let p = &mut self.album.items[index];
                if fs::read(&p.path).map_err(|e| e.to_string())? == data {
                    if p.pages.last() != Some(&page) {
                        p.pages.push(page);
                    }
                    return Ok(());
                }
            }
        }
        let n = self.album.items.len();
        let path = self
            .album
            ._cache
            .path()
            .join(format!("p{page:04}-{:04}.{ext}", n + 1));
        fs::write(&path, data).map_err(|e| format!("暂存图片失败：{e}"))?;
        let thumb = rgb.thumbnail(166, 110).into_rgb8();
        // A large catalogue should only keep the current eight thumbnails in RAM.
        fs::write(path.with_extension("thumb"), thumb.as_raw())
            .map_err(|e| format!("暂存预览失败：{e}"))?;
        indices.push(n);
        self.album.items.push(Picture {
            pages: vec![page],
            width: rgb.width(),
            height: rgb.height(),
            thumb_size: thumb.dimensions(),
            path,
        });
        Ok(())
    }
}
fn decode(
    img: &PdfPageImageObject<'_>,
    min: (u32, u32),
) -> Result<Option<(Vec<u8>, DynamicImage, &'static str)>> {
    let w = img.width().map_err(|e| e.to_string())?;
    let h = img.height().map_err(|e| e.to_string())?;
    if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 90_000_000 {
        return Err("图片尺寸超出范围".into());
    }
    let (w, h) = (w as u32, h as u32);
    if w < min.0 || h < min.1 {
        return Ok(None);
    }
    if img.filters().len() == 1 && img.filters().get(0).is_ok_and(|f| f.name() == "DCTDecode") {
        let bytes = img.get_raw_image_data().map_err(|e| e.to_string())?;
        if let Ok(image) = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg) {
            return Ok(Some((bytes, image, "jpg")));
        }
    }
    let bitmap = img.get_raw_bitmap().map_err(|e| e.to_string())?;
    let (w, h) = (bitmap.width() as u32, bitmap.height() as u32);
    if w == 0 || h == 0 {
        return Err("无效位图".into());
    }
    let fmt = bitmap.format().map_err(|e| e.to_string())?;
    let mut pixels = bitmap.as_rgba_bytes();
    let image = if matches!(fmt, PdfBitmapFormat::Gray) {
        let stride = pixels.len() / h as usize;
        if stride < w as usize {
            return Err("缺少像素".into());
        }
        for row in 1..h as usize {
            pixels.copy_within(row * stride..row * stride + w as usize, row * w as usize);
        }
        pixels.truncate(w as usize * h as usize);
        DynamicImage::ImageLuma8(GrayImage::from_raw(w, h, pixels).ok_or("灰度数据无效")?)
    } else {
        if matches!(fmt, PdfBitmapFormat::BGRx) {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
        }
        DynamicImage::ImageRgba8(RgbaImage::from_raw(w, h, pixels).ok_or("像素数据无效")?)
    };
    let mut encoded = Cursor::new(vec![]);
    image
        .write_to(&mut encoded, ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(Some((encoded.into_inner(), image, "png")))
}

pub(crate) fn scan(input: &Path, min: (u32, u32), dedup: bool) -> Result<Album> {
    let doc = Document::open(input)?;
    let mut s = Scanner {
        album: Album {
            _cache: tempfile::tempdir().map_err(|e| e.to_string())?,
            items: vec![],
            skipped: 0,
        },
        min,
        dedup,
        seen: HashMap::new(),
        objects: 0,
    };
    for i in 0..doc.len() {
        let page = doc.page(i)?;
        let objects = page.objects();
        for j in objects.as_range() {
            s.visit(objects.get(j).map_err(|e| e.to_string())?, i + 1, 0)?;
        }
    }
    Ok(s.album)
}
pub(crate) fn copy(image: &Picture, path: &Path) -> Result<()> {
    let mut out =
        NamedTempFile::new_in(path.parent().ok_or("请选择保存位置")?).map_err(|e| e.to_string())?;
    std::io::copy(
        &mut fs::File::open(&image.path).map_err(|e| e.to_string())?,
        &mut out,
    )
    .map_err(|e| e.to_string())?;
    out.flush().map_err(|e| e.to_string())?;
    out.persist_noclobber(path)
        .map_err(|e| format!("无法保存 {}：{}", path.display(), e.error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixels_dedup_original_pages_filter_export() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("含图.pdf");
        crate::pdf::raster_pdf::write_pages(&input, 3, |i| {
            Ok((
                RgbImage::from_pixel(23, 11, image::Rgb([255, 0, if i == 1 { 50 } else { 0 }])),
                100.,
                100.,
            ))
        })
        .unwrap();
        let album = scan(&input, (0, 0), true).unwrap();
        assert_eq!(album.items.len(), 2);
        assert_eq!(album.items[0].pages, [1, 3]);
        assert!(album.items[0].thumb().unwrap().width() <= 166);
        let dest = dir.path().join("out.png");
        copy(&album.items[0], &dest).unwrap();
        assert!(copy(&album.items[1], &dest).is_err());
        assert_eq!(
            image::open(dest).unwrap().to_rgb8().get_pixel(2, 5).0,
            [255, 0, 0]
        );
        assert_eq!(scan(&input, (24, 0), false).unwrap().items.len(), 0);
        assert_eq!(scan(&input, (23, 11), false).unwrap().items.len(), 3);
    }

    #[test]
    fn jpeg_in_a_nested_form_is_exported_byte_for_byte() {
        use crate::pdf::structure::Pdf;
        use base64::{Engine, engine::general_purpose::STANDARD};
        use serde_json::json;

        let t = tempfile::tempdir().unwrap();
        let raw = t.path().join("raw.pdf");
        crate::pdf::fixture::pdf(&raw, &[(100, 100, "q 50 0 0 50 20 20 cm /Form Do Q")]);
        let mut pdf = Pdf::edit(&raw).unwrap();
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&RgbImage::from_pixel(15, 12, image::Rgb([12, 85, 221])))
            .unwrap();
        let pic=pdf.new_stream(json!({"dict":{"/Type":"/XObject","/Subtype":"/Image","/Width":15,"/Height":12,
            "/ColorSpace":"/DeviceRGB","/BitsPerComponent":8,"/Filter":"/DCTDecode"},"data":STANDARD.encode(&jpeg)}));
        let form = pdf.new_stream(
            json!({"dict":{"/Type":"/XObject","/Subtype":"/Form","/BBox":[0,0,1,1],
            "/Resources":{"/XObject":{"/Photo":pic}}},"data":STANDARD.encode("/Photo Do")}),
        );
        let id = pdf.data["pages"][0]["object"].as_str().unwrap().to_owned();
        let mut page = pdf.dict(&id).clone();
        page["/Resources"] = json!({"/XObject":{"/Form":form}});
        pdf.set(&id, page);
        let src = t.path().join("nested.pdf");
        pdf.write(&src).unwrap();
        let album = scan(&src, (0, 0), true).unwrap();
        assert_eq!(album.items.len(), 1);
        let photo = &album.items[0];
        assert_eq!(photo.path.extension().unwrap(), "jpg");
        assert_eq!(fs::read(&photo.path).unwrap(), jpeg);
    }
}
