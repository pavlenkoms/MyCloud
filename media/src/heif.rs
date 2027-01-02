// Build an FFmpeg filter graph from the primary item's properties. Older
// demuxers expose each HEIC tile as its own stream and ignore irot.
use anyhow::{ensure, Context, Result};
use std::collections::BTreeMap;

fn take<'a>(data: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (a, b) = data.split_at_checked(n).context("truncated HEIF")?;
    *data = b;
    Ok(a)
}
fn short(data: &mut &[u8]) -> Result<u16> {
    Ok(u16::from_be_bytes(take(data, 2)?.try_into()?))
}
fn long(data: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_be_bytes(take(data, 4)?.try_into()?))
}
type Item<'a> = (&'a [u8], &'a [u8]);
fn item<'a>(data: &mut &'a [u8]) -> Result<Item<'a>> {
    let size = long(data)? as usize;
    ensure!(size >= 8);
    let kind = take(data, 4)?;
    Ok((kind, take(data, size - 8)?))
}
fn find<'a>(mut data: &'a [u8], name: &[u8]) -> Result<&'a [u8]> {
    while !data.is_empty() {
        let (kind, payload) = item(&mut data)?;
        if kind == name {
            return Ok(payload);
        }
    }
    anyhow::bail!("missing HEIF item")
}
#[derive(Default)]
struct Properties {
    width: u32,
    height: u32,
    transform: String,
}

pub fn filter(mut bytes: &[u8]) -> Result<String> {
    let (kind, brands) = item(&mut bytes)?;
    ensure!(
        kind == b"ftyp"
            && matches!(
                brands.get(..4),
                Some(b"heic" | b"heix" | b"mif1" | b"hevc" | b"hevx" | b"avif")
            )
    );
    let mut meta = find(bytes, b"meta")?;
    take(&mut meta, 4)?;
    let mut pitm = find(meta, b"pitm")?;
    ensure!(long(&mut pitm)? == 0);
    let primary = short(&mut pitm)?;
    let iprp = find(meta, b"iprp")?;
    let mut ipco = find(iprp, b"ipco")?;
    let mut props = vec![];
    while !ipco.is_empty() {
        ensure!(props.len() < 127);
        props.push(item(&mut ipco)?);
    }
    let mut ipma = find(iprp, b"ipma")?;
    ensure!(long(&mut ipma)? == 0);
    let n = long(&mut ipma)?;
    ensure!(n <= 512);
    let mut items = BTreeMap::new();
    for _ in 0..n {
        let id = short(&mut ipma)?;
        let mut p = Properties::default();
        for _ in 0..take(&mut ipma, 1)?[0] {
            let idx = take(&mut ipma, 1)?[0] & 127;
            if idx == 0 {
                continue;
            }
            let &(tag, mut data) = props.get(idx as usize - 1).context("unknown property")?;
            match tag {
                b"ispe" => {
                    take(&mut data, 4)?;
                    p.width = long(&mut data)?;
                    p.height = long(&mut data)?;
                    ensure!(
                        (1..=16000).contains(&p.width)
                            && (1..=16000).contains(&p.height)
                            && p.width * p.height <= 32_000_000
                    );
                }
                b"irot" => p.transform.push_str(
                    ["", "transpose=cclock,", "hflip,vflip,", "transpose=clock,"]
                        [(take(&mut data, 1)?[0] & 3) as usize],
                ),
                b"imir" => p.transform.push_str(if take(&mut data, 1)?[0] & 1 == 0 {
                    "hflip,"
                } else {
                    "vflip,"
                }),
                _ => {}
            }
        }
        ensure!(items.insert(id, p).is_none());
    }
    let image = items.get(&primary).context("missing primary image")?;
    ensure!(image.width > 0);
    let mut info = find(meta, b"iinf")?;
    ensure!(long(&mut info)? == 0);
    let mut format = None;
    for _ in 0..short(&mut info)? {
        let (name, mut entry) = item(&mut info)?;
        ensure!(name == b"infe" && take(&mut entry, 4)?[0] == 2);
        if short(&mut entry)? == primary {
            take(&mut entry, 2)?;
            format = Some(take(&mut entry, 4)?);
            break;
        }
    }
    let mut graph = String::new();
    match format.context("missing image type")? {
        b"hvc1" | b"av01" | b"jpeg" => graph.push_str(&format!("[0:i:{primary}]")),
        b"grid" => {
            let mut refs = find(meta, b"iref")?;
            ensure!(long(&mut refs)? == 0);
            loop {
                let (tag, mut links) = item(&mut refs)?;
                if tag != b"dimg" || short(&mut links)? != primary {
                    continue;
                }
                let count = u32::from(short(&mut links)?);
                ensure!((2..=128).contains(&count));
                let mut dims = None;
                for _ in 0..count {
                    let id = short(&mut links)?;
                    let tile = items.get(&id).context("missing tile")?;
                    ensure!(tile.width > 0 && tile.transform.is_empty());
                    let size = (tile.width, tile.height);
                    ensure!(*dims.get_or_insert(size) == size);
                    graph.push_str(&format!("[0:i:{id}]"));
                }
                let (w, h) = dims.context("empty grid")?;
                let (cols, rows) = (image.width.div_ceil(w), image.height.div_ceil(h));
                ensure!(
                    cols * rows == count
                        && u64::from(w) * u64::from(h) * u64::from(count) <= 32_000_000
                );
                graph.push_str(&format!(
                    "xstack=inputs={count}:grid={cols}x{rows},crop={}:{},",
                    image.width, image.height
                ));
                break;
            }
        }
        _ => anyhow::bail!("unsupported primary image"),
    }
    graph.push_str(&image.transform);
    graph.push_str("scale=480:480:force_original_aspect_ratio=decrease[out]");
    Ok(graph)
}
