use anyhow::Result;
use std::io::{BufReader, Read, Seek};
pub fn thumbnail(input: impl Read + Seek, edge: u32) -> Result<Vec<u8>> {
    let mut reader = image::ImageReader::new(BufReader::new(input)).with_guessed_format()?;
    #[cfg(feature = "turbojpeg")]
    if reader.format() == Some(image::ImageFormat::Jpeg) {
        let mut file = reader.into_inner();
        if let Some(output) = fast_jpeg(&mut file, edge)? {
            return Ok(output);
        }
        file.rewind()?;
        reader = image::ImageReader::with_format(file, image::ImageFormat::Jpeg);
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits.max_image_width = Some(16000);
    limits.max_image_height = Some(16000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    use image::ImageDecoder;
    anyhow::ensure!(decoder.total_bytes() <= 128 * 1024 * 1024);
    let orientation = decoder.orientation()?;
    let mut image = image::DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    encode(image, edge)
}

fn encode(image: image::DynamicImage, edge: u32) -> Result<Vec<u8>> {
    let scaled = image.thumbnail(edge, edge).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&scaled)?;
    Ok(out)
}

#[derive(Default, Debug)]
pub struct Metadata {
    pub date: Option<String>,
    pub coordinates: Option<(f64, f64)>,
    pub place: Option<String>,
}
fn nearest(lat: f64, lon: f64) -> Option<String> {
    use std::sync::OnceLock;
    type City = (f64, f64, String);
    static CITIES: OnceLock<Vec<City>> = OnceLock::new();
    let cities = CITIES.get_or_init(|| {
        include_str!("cities.tsv")
            .lines()
            .filter_map(|row| {
                let mut p = row.split('\t');
                let y = p.next()?.parse().ok()?;
                let x = p.next()?.parse().ok()?;
                let (ru, en) = (p.next()?, p.next()?);
                Some((
                    y,
                    x,
                    if ru == en {
                        ru.into()
                    } else {
                        format!("{ru} · {en}")
                    },
                ))
            })
            .collect()
    });
    let cos = lat.to_radians().cos();
    let mut best = 0.25;
    let mut result = None;
    for (y, x, name) in cities {
        let dy = (y - lat).abs();
        if dy > 0.5 {
            continue;
        }
        let dx = (x - lon).abs();
        let distance = dy * dy + (dx.min(360.0 - dx) * cos).powi(2);
        if distance < best {
            best = distance;
            result = Some(name.clone());
        }
    }
    result
}
pub fn metadata(input: impl Read + Seek) -> Metadata {
    use exif::{In, Tag, Value};
    let Ok(exif) = exif::Reader::new().read_from_container(&mut BufReader::new(input)) else {
        return Metadata::default();
    };
    let ascii = |tag| match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Ascii(v) => std::str::from_utf8(v.first()?).ok(),
        _ => None,
    };
    let coord = |tag, reference, positive, negative, max: f64| -> Option<f64> {
        let Value::Rational(r) = &exif.get_field(tag, In::PRIMARY)?.value else {
            return None;
        };
        if r.len() != 3 {
            return None;
        }
        let degrees = r[0].to_f64() + r[1].to_f64() / 60. + r[2].to_f64() / 3600.;
        if !degrees.is_finite() || degrees > max {
            return None;
        }
        let side = ascii(reference)?;
        if side == positive {
            Some(degrees)
        } else if side == negative {
            Some(-degrees)
        } else {
            None
        }
    };
    let coordinates = coord(Tag::GPSLatitude, Tag::GPSLatitudeRef, "N", "S", 90.).zip(coord(
        Tag::GPSLongitude,
        Tag::GPSLongitudeRef,
        "E",
        "W",
        180.,
    ));
    let date = ascii(Tag::DateTimeOriginal)
        .or_else(|| ascii(Tag::DateTime))
        .and_then(|v| {
            let dt = exif::DateTime::from_ascii(v.as_bytes()).ok()?;
            Some(format!("{:04}-{:02}-{:02}", dt.year, dt.month, dt.day))
        });
    Metadata {
        date,
        coordinates,
        place: coordinates.and_then(|(y, x)| nearest(y, x)),
    }
}
pub fn inspect(file: std::fs::File) -> Metadata {
    // Parse a bounded prefix. Do not read an entire video or raw photograph for metadata.
    let mut data = Vec::new();
    if file.take(256 * 1024).read_to_end(&mut data).is_err() {
        return Metadata::default();
    }
    metadata(std::io::Cursor::new(data))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn formats() -> Result<()> {
        for kind in [
            image::ImageFormat::Jpeg,
            image::ImageFormat::Png,
            image::ImageFormat::WebP,
        ] {
            let mut data = Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(48, 24).write_to(&mut data, kind)?;
            data.set_position(0);
            let small = image::load_from_memory(&thumbnail(data, 12)?)?;
            assert_eq!((small.width(), small.height()), (12, 6));
        }
        Ok(())
    }
    #[test]
    fn gps_date() -> Result<()> {
        use exif::{Field, In, Rational, Tag, Value};
        let field = |tag, value| Field {
            tag,
            ifd_num: In::PRIMARY,
            value,
        };
        let ascii = |v: &str| Value::Ascii(vec![v.as_bytes().to_vec()]);
        let angle = |d, m| {
            Value::Rational(vec![
                Rational::from((d, 1)),
                Rational::from((m, 1)),
                Rational::from((0, 1)),
            ])
        };
        let fields = [
            field(Tag::DateTimeOriginal, ascii("2025:04:17 12:45:00")),
            field(Tag::GPSLatitudeRef, ascii("N")),
            field(Tag::GPSLatitude, angle(48, 51)),
            field(Tag::GPSLongitudeRef, ascii("E")),
            field(Tag::GPSLongitude, angle(2, 21)),
        ];
        let mut writer = exif::experimental::Writer::new();
        for f in &fields {
            writer.push_field(f)
        }
        let mut buf = Cursor::new(Vec::new());
        writer.write(&mut buf, false)?;
        buf.set_position(0);
        let m = metadata(buf);
        assert_eq!(m.date.as_deref(), Some("2025-04-17"));
        assert_eq!(m.coordinates, Some((48.85, 2.35)));
        assert!(m.place.unwrap().contains("Paris"));
        Ok(())
    }
}

pub type Handler = fn(std::fs::File, u32) -> Result<Vec<u8>>;
#[derive(Default)]
pub struct Registry(std::collections::HashMap<String, Handler>);
impl Registry {
    pub fn register(&mut self, mime: &str, handler: Handler) {
        self.0.insert(mime.into(), handler);
    }
    pub fn can_prefetch(&self, mime: &str) -> bool {
        !self.0.contains_key(mime)
            && matches!(
                mime,
                "image/jpeg" | "image/png" | "image/gif" | "image/webp"
            )
    }
    pub fn render_bytes(&self, bytes: &[u8], size: u32) -> Result<Vec<u8>> {
        #[cfg(feature = "turbojpeg")]
        if bytes.starts_with(&[0xff, 0xd8]) {
            if let Some(jpeg) = decode_jpeg(bytes, size)? {
                return Ok(jpeg);
            }
        }
        thumbnail(std::io::Cursor::new(bytes), size)
    }
    pub fn render(&self, mime: &str, file: std::fs::File, size: u32) -> Result<Vec<u8>> {
        if let Some(handler) = self.0.get(mime) {
            handler(file, size)
        } else {
            thumbnail(file, size)
        }
    }
}
#[test]
fn plugin_dispatch() {
    let mut registry = Registry::default();
    registry.register("application/x-test", |_, size| {
        Ok(size.to_be_bytes().to_vec())
    });
    let f = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
    assert_eq!(
        registry.render("application/x-test", f, 24).unwrap(),
        24u32.to_be_bytes()
    );
}

#[cfg(feature = "turbojpeg")]
fn fast_jpeg(input: &mut (impl Read + Seek), edge: u32) -> Result<Option<Vec<u8>>> {
    // Keep the streaming decoder for large compressed files and CMYK.
    const MAX: u64 = 32 * 1024 * 1024;
    let len = input.seek(std::io::SeekFrom::End(0))?;
    if len > MAX {
        return Ok(None);
    }
    input.rewind()?;
    let mut bytes = Vec::with_capacity(len as usize);
    input.take(MAX).read_to_end(&mut bytes)?;
    decode_jpeg(&bytes, edge)
}

#[cfg(feature = "turbojpeg")]
fn decode_jpeg(bytes: &[u8], edge: u32) -> Result<Option<Vec<u8>>> {
    use turbojpeg::{Colorspace, Decompressor, Image, PixelFormat, ScalingFactor as Scale};
    let mut decoder = Decompressor::new()?;
    decoder.set_scan_limit(100)?;
    decoder.set_max_memory(Some(64 * 1024 * 1024))?;
    let header = decoder.read_header(bytes)?;
    if header.is_lossless
        || !matches!(
            header.colorspace,
            Colorspace::RGB | Colorspace::YCbCr | Colorspace::Gray
        )
    {
        return Ok(None);
    }
    anyhow::ensure!(
        header.width <= 16000
            && header.height <= 16000
            && header.width * header.height * 3 <= 128 * 1024 * 1024,
        "JPEG dimensions exceed limits"
    );
    let scale = [Scale::ONE_EIGHTH, Scale::ONE_QUARTER, Scale::ONE_HALF]
        .into_iter()
        .find(|&factor| {
            let size = header.scaled(factor);
            size.width.max(size.height) >= edge as usize
        })
        .unwrap_or(Scale::ONE);
    decoder.set_scaling_factor(scale)?;
    let size = header.scaled(scale);
    let mut output = Image {
        pixels: vec![0; size.width * size.height * 3],
        width: size.width,
        height: size.height,
        pitch: 3 * size.width,
        format: PixelFormat::RGB,
    };
    decoder.decompress(bytes, output.as_deref_mut())?;
    let rgb = image::RgbImage::from_raw(size.width as u32, size.height as u32, output.pixels)
        .ok_or_else(|| anyhow::anyhow!("invalid RGB buffer"))?;
    let mut result = image::DynamicImage::ImageRgb8(rgb);
    if let Some(orientation) = exif::Reader::new()
        .read_from_container(&mut std::io::Cursor::new(bytes))
        .ok()
        .and_then(|ex| {
            ex.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?
                .value
                .get_uint(0)
        })
        .and_then(|value| image::metadata::Orientation::from_exif(value.try_into().ok()?))
    {
        result.apply_orientation(orientation);
    }
    Ok(Some(encode(result, edge)?))
}
