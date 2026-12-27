use std::{borrow::Cow, ops::Range};

fn space(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn boundary(b: u8) -> bool {
    space(b) || b"()<>[]{}/%".contains(&b)
}

fn hex(b: u8) -> Result<u8, String> {
    (b as char)
        .to_digit(16)
        .map(|n| n as u8)
        .ok_or_else(|| "PDF 中的十六进制数字无效".into())
}

pub(super) fn name(raw: &[u8]) -> Result<Cow<'_, str>, String> {
    if !raw.starts_with(b"/") {
        return Err("PDF 内容流缺少资源名".into());
    }
    let invalid = "PDF 资源名编码无效";
    if !raw.contains(&b'#') {
        return Ok(Cow::Borrowed(
            std::str::from_utf8(raw).map_err(|_| invalid)?,
        ));
    }
    let mut decoded = Vec::with_capacity(raw.len());
    let mut bytes = raw.iter().copied();
    while let Some(b) = bytes.next() {
        decoded.push(if b == b'#' {
            hex(bytes.next().ok_or(invalid)?)? << 4 | hex(bytes.next().ok_or(invalid)?)?
        } else {
            b
        });
    }
    Ok(Cow::Owned(String::from_utf8(decoded).map_err(|_| invalid)?))
}

pub(super) struct Scanner<'a> {
    data: &'a [u8],
    pos: usize,
    pub args: Vec<&'a [u8]>,
    pub range: Range<usize>,
    pub text: Vec<u8>,
    pub watermark: bool,
}

impl<'a> Scanner<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            args: Vec::new(),
            range: 0..0,
            text: Vec::new(),
            watermark: false,
        }
    }

    fn byte(&mut self) -> Result<u8, String> {
        let b = *self.data.get(self.pos).ok_or("PDF 内容流意外结束")?;
        self.pos += 1;
        Ok(b)
    }

    fn skip(&mut self) {
        while let Some(&b) = self.data.get(self.pos) {
            if b == b'%' {
                while self
                    .data
                    .get(self.pos)
                    .is_some_and(|&v| !matches!(v, b'\r' | b'\n'))
                {
                    self.pos += 1;
                }
            } else if space(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn literal(&mut self, collect: bool) -> Result<(), String> {
        let mut depth = 1usize;
        loop {
            let mut b = self.byte()?;
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                b'\r' => {
                    self.pos += usize::from(self.data.get(self.pos) == Some(&b'\n'));
                    b = b'\n';
                }
                b'\\' => {
                    b = match self.byte()? {
                        b'\r' => {
                            self.pos += usize::from(self.data.get(self.pos) == Some(&b'\n'));
                            continue;
                        }
                        b'\n' => continue,
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'b' => 8,
                        b'f' => 12,
                        digit @ b'0'..=b'7' => {
                            let mut n = digit - b'0';
                            for _ in 0..2 {
                                let Some(v @ b'0'..=b'7') = self.data.get(self.pos).copied() else {
                                    break;
                                };
                                n = (n << 3) | (v - b'0');
                                self.pos += 1;
                            }
                            n
                        }
                        other => other,
                    }
                }
                _ => {}
            }
            if collect {
                self.text.push(b);
            }
        }
    }

    fn hex_string(&mut self, collect: bool) -> Result<(), String> {
        let mut high = None;
        loop {
            let b = self.byte()?;
            if b == b'>' {
                break;
            }
            if space(b) {
                continue;
            }
            let digit = hex(b)?;
            if let Some(n) = high.take() {
                if collect {
                    self.text.push(n | digit);
                }
            } else {
                high = Some(digit << 4);
            }
        }
        if collect && let Some(n) = high {
            self.text.push(n);
        }
        Ok(())
    }

    // Composite objects are a single operand. Only top-level strings and direct
    // array elements can contribute text; property dictionaries never do.
    fn token(&mut self, depth: usize, collect: bool) -> Result<&'a [u8], String> {
        if depth > 64 {
            return Err("PDF 内容流中的数组或字典嵌套过深".into());
        }
        let start = self.pos;
        match self.byte()? {
            b'(' => self.literal(collect)?,
            b'<' if self.data.get(self.pos) == Some(&b'<') => {
                self.pos += 1;
                loop {
                    self.skip();
                    if self.data[self.pos..].starts_with(b">>") {
                        self.pos += 2;
                        break;
                    }
                    let key = self.token(depth + 1, false)?;
                    self.skip();
                    let value = self.token(depth + 1, false)?;
                    if depth == 0
                        && key.starts_with(b"/")
                        && value.starts_with(b"/")
                        && matches!(&*name(key)?, "/Type" | "/Subtype")
                        && name(value)? == "/Watermark"
                    {
                        self.watermark = true;
                    }
                }
            }
            b'<' => self.hex_string(collect)?,
            b'[' => loop {
                self.skip();
                if self.data.get(self.pos) == Some(&b']') {
                    self.pos += 1;
                    break;
                }
                self.token(depth + 1, collect && depth == 0)?;
            },
            b']' | b')' | b'>' | b'{' | b'}' => return Err("PDF 内容流中的分隔符不匹配".into()),
            _ => {
                while self.data.get(self.pos).is_some_and(|&b| !boundary(b)) {
                    self.pos += 1;
                }
            }
        }
        Ok(&self.data[start..self.pos])
    }

    pub fn next(&mut self) -> Result<Option<&'a [u8]>, String> {
        self.args.clear();
        self.text.clear();
        self.watermark = false;
        self.skip();
        if self.pos == self.data.len() {
            return Ok(None);
        }
        let start = self.pos;
        loop {
            let token = self.token(0, true)?;
            if !matches!(
                token[0],
                b'/' | b'(' | b'<' | b'[' | b'+' | b'-' | b'.' | b'0'..=b'9'
            ) && !matches!(token, b"true" | b"false" | b"null")
            {
                match token {
                    b"BI" if self.args.is_empty() => self.inline_image()?,
                    b"BI" | b"ID" | b"EI" => return Err("PDF 内联图像的标记不完整".into()),
                    _ => {}
                }
                self.range = start..self.pos;
                return Ok(Some(token));
            }
            if self.args.len() >= 256 {
                return Err("PDF 绘图指令的参数过多".into());
            }
            self.args.push(token);
            self.skip();
        }
    }

    fn inline_image(&mut self) -> Result<(), String> {
        let invalid = "无法确定 PDF 内联图像的边界";
        let (mut width, mut height, mut bits, mut channels) = (None, None, None, None);
        let mut mask = false;
        let mut filter = None;
        loop {
            self.skip();
            let key = self.token(0, false)?;
            if key == b"ID" {
                break;
            }
            self.skip();
            let value = self.token(0, false)?;
            let integer = || std::str::from_utf8(value).ok()?.parse::<usize>().ok();
            match &*name(key)? {
                "/W" | "/Width" => width = integer(),
                "/H" | "/Height" => height = integer(),
                "/BPC" | "/BitsPerComponent" => bits = integer(),
                "/IM" | "/ImageMask" => mask = value == b"true",
                "/CS" | "/ColorSpace" if value.starts_with(b"/") => {
                    channels = match &*name(value)? {
                        "/G" | "/DeviceGray" | "/I" | "/Indexed" => Some(1usize),
                        "/RGB" | "/DeviceRGB" => Some(3),
                        "/CMYK" | "/DeviceCMYK" => Some(4),
                        _ => None,
                    }
                }
                "/F" | "/Filter" => filter = Some(value),
                _ => {}
            }
        }
        if !space(self.byte()?) {
            return Err(invalid.into());
        }
        if self.data[self.pos - 1..].starts_with(b"\r\n") {
            self.pos += 1;
        }
        if mask {
            bits = Some(1);
            channels = Some(1);
        }
        let data = &self.data[self.pos..];
        let len = match (filter, width, height, bits, channels) {
            (None, Some(w), Some(h), Some(b), Some(c)) => w
                .checked_mul(c)
                .and_then(|n| n.checked_mul(b))
                .and_then(|n| n.div_ceil(8).checked_mul(h))
                .ok_or(invalid)?,
            (Some(b"/A85" | b"/ASCII85Decode"), ..) => {
                data.windows(2).position(|p| p == b"~>").ok_or(invalid)? + 2
            }
            (Some(b"/AHx" | b"/ASCIIHexDecode"), ..) => {
                data.iter().position(|&b| b == b'>').ok_or(invalid)? + 1
            }
            _ => {
                // Never guess which EI closes an opaque payload: a second possible
                // terminator (even on a later image) makes this stream ambiguous.
                let mut ends = data
                    .windows(2)
                    .enumerate()
                    .filter(|&(i, p)| p == b"EI" && data.get(i + 2).is_none_or(|&b| boundary(b)));
                let (i, _) = ends.next().ok_or(invalid)?;
                if i == 0 || ends.next().is_some() {
                    return Err(invalid.into());
                }
                i - 1
            }
        };
        if !data.get(len).is_some_and(|&b| space(b)) {
            return Err(invalid.into());
        }
        self.pos += len;
        while self.data.get(self.pos).is_some_and(|&b| space(b)) {
            self.pos += 1;
        }
        if self.token(0, false)? != b"EI" {
            return Err(invalid.into());
        }
        Ok(())
    }
}
