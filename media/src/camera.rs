use crate::{encode, thumbnail};
use anyhow::{ensure, Context, Result};
use exif::{In, Tag};
use image::metadata::Orientation;
use std::io::{Cursor, Read, Seek, SeekFrom};

// Run only in the disposable worker. Never interpret sensor strips as RGB.
pub fn raw_preview(mut file: impl Read + Seek) -> Result<Vec<u8>> {
    let mut prefix = Vec::new();
    (&mut file).take(1024 * 1024).read_to_end(&mut prefix)?;
    let (offset, length, orientation) =
        if prefix.starts_with(b"FUJIFILMCCD-RAW ") && prefix.len() >= 92 {
            let field = |at| u32::from_be_bytes(prefix[at..at + 4].try_into().unwrap());
            (field(84), field(88), None)
        } else {
            let fields = exif::Reader::new().read_raw(prefix)?;
            let value = |tag, i| fields.get_field(tag, i)?.value.get_uint(0);
            // JPEGInterchangeFormat (IFD1 and vendor previews), or a single
            // JPEG-compressed TIFF strip. Prefer the largest usable preview.
            (0..8)
                .filter_map(|n| {
                    let i = In(n);
                    let (start, len) = value(Tag::JPEGInterchangeFormat, i)
                        .zip(value(Tag::JPEGInterchangeFormatLength, i))
                        .or_else(|| {
                            if !matches!(value(Tag::Compression, i), Some(6 | 7)) {
                                return None;
                            }
                            value(Tag::StripOffsets, i).zip(value(Tag::StripByteCounts, i))
                        })?;
                    let orientation =
                        value(Tag::Orientation, i).or_else(|| value(Tag::Orientation, In::PRIMARY));
                    Some((start, len, orientation))
                })
                .filter(|(_, len, _)| (4..=16 * 1024 * 1024).contains(len))
                .max_by_key(|(_, len, _)| *len)
                .context("no embedded JPEG")?
        };
    ensure!((4..=16 * 1024 * 1024).contains(&length));
    file.seek(SeekFrom::Start(offset.into()))?;
    let mut bytes = vec![0; length as usize];
    file.read_exact(&mut bytes)?;
    ensure!(bytes.starts_with(&[0xff, 0xd8, 0xff]));
    let reader = image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Jpeg);
    let (w, h) = reader.into_dimensions()?;
    ensure!(w <= 16000 && h <= 16000 && u64::from(w) * u64::from(h) <= 32_000_000);
    let small = thumbnail(Cursor::new(&bytes), 480)?;
    // thumbnail already honors the JPEG's own orientation.
    let own = exif::Reader::new()
        .read_from_container(&mut Cursor::new(&bytes))
        .ok()
        .is_some_and(|e| e.get_field(Tag::Orientation, In::PRIMARY).is_some());
    if let Some(rotation) = orientation
        .filter(|o| !own && *o > 1)
        .and_then(|o| Orientation::from_exif(o.try_into().ok()?))
    {
        let mut image = image::load_from_memory(&small)?;
        image.apply_orientation(rotation);
        return encode(image, 480);
    }
    Ok(small)
}

pub fn validate_preview(bytes: &[u8]) -> Result<()> {
    ensure!(bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9]));
    let (w, h) = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg)
        .into_dimensions()?;
    ensure!((1..=480).contains(&w) && (1..=480).contains(&h));
    Ok(())
}
