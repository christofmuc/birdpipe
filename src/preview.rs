//! Nikon classic TIFF: follow IFD0's SubIFDs, never scan arbitrary raw sensor bytes.
use crate::input::{self, Entry};
use anyhow::{Context, Result, ensure};
use image::{ImageDecoder, codecs::jpeg::JpegDecoder};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::Instant,
};

struct Header<'a> {
    bytes: &'a [u8],
    little: bool,
}

impl Header<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let v = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(v)
        } else {
            u16::from_be_bytes(v)
        })
    }

    fn long(&self, at: usize) -> Option<usize> {
        let v = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(
            (if self.little {
                u32::from_le_bytes(v)
            } else {
                u32::from_be_bytes(v)
            }) as usize,
        )
    }

    fn values(&self, dir: usize, tag: u16) -> Option<Vec<usize>> {
        let count = self.u16(dir)? as usize;
        for i in 0..count.min(1024) {
            let at = dir + 2 + 12 * i;
            if self.u16(at)? != tag {
                continue;
            }
            let n = self.long(at + 4)?;
            let typ = self.u16(at + 2)?;
            if !(1..=64).contains(&n) || !matches!(typ, 4 | 13) {
                return None;
            }
            let start = if n == 1 { at + 8 } else { self.long(at + 8)? };
            return (0..n)
                .map(|j| self.long(start.checked_add(j * 4)?))
                .collect();
        }
        None
    }

    fn jpeg(&self, dir: usize) -> Option<(usize, usize)> {
        let offset = *self.values(dir, 513)?.first()?;
        let size = *self.values(dir, 514)?.first()?;
        (4..=64 * 1024 * 1024)
            .contains(&size)
            .then_some((offset, size))
    }
}

fn header(bytes: &[u8]) -> Result<(Header<'_>, usize)> {
    let little = match bytes.get(..4) {
        Some(b"II*\0") => true,
        Some(b"MM\0*") => false,
        _ => anyhow::bail!("Expected a classic TIFF NEF header"),
    };
    let h = Header { bytes, little };
    let root = h.long(4).context("Missing IFD0")?;
    Ok((h, root))
}

// Nikon Transfer can append a replacement IFD0 after the sensor payload.
// Read just that directory and relocate it in our private copy for both
// preview lookup and EXIF. Its offsets into the original prefix remain valid.
fn read_header(file: &mut (impl Read + Seek)) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(2 * 1024 * 1024).read_to_end(&mut bytes)?;
    let (h, root) = header(&bytes)?;
    let little = h.little;
    if h.u16(root)
        .is_some_and(|n| bytes.len() - root >= 6 + 12 * usize::from(n))
    {
        return Ok(bytes);
    }
    file.seek(SeekFrom::Start(root as u64))?;
    let mut count = [0; 2];
    file.read_exact(&mut count)
        .context("Reading relocated Nikon IFD0")?;
    let n = if little {
        u16::from_le_bytes(count)
    } else {
        u16::from_be_bytes(count)
    };
    ensure!((1..=1024).contains(&n), "Invalid Nikon IFD0 entry count");
    let offset = bytes.len() as u32;
    let pointer = if little {
        offset.to_le_bytes()
    } else {
        offset.to_be_bytes()
    };
    bytes[4..8].copy_from_slice(&pointer);
    bytes.extend(count);
    let at = bytes.len();
    bytes.resize(at + 12 * usize::from(n) + 4, 0);
    file.read_exact(&mut bytes[at..])
        .context("Truncated Nikon IFD0")?;
    Ok(bytes)
}

fn best(file: &mut (impl Read + Seek), bytes: &[u8]) -> Result<(Vec<u8>, u32, u32)> {
    let (h, root) = header(bytes)?;
    let dirs = h.values(root, 330).context("Missing Nikon SubIFDs")?;
    let length = file.seek(SeekFrom::End(0))?;
    let mut chosen = None;
    let mut area = 0;
    for (offset, size) in dirs.into_iter().filter_map(|dir| h.jpeg(dir)) {
        if offset as u64 + size as u64 > length {
            continue;
        }
        file.seek(SeekFrom::Start(offset as u64))?;
        let mut jpeg = vec![0; size];
        file.read_exact(&mut jpeg)?;
        if !jpeg.starts_with(&[255, 216]) || !jpeg.ends_with(&[255, 217]) {
            continue;
        }
        let Ok(decoder) = JpegDecoder::new(Cursor::new(&jpeg)) else {
            continue;
        };
        let (w, h) = decoder.dimensions();
        let pixels = w as u64 * h as u64;
        if w.max(h) >= 640 && pixels > area && pixels <= 120_000_000 {
            area = pixels;
            chosen = Some((jpeg, w, h));
        }
    }
    chosen.context("No supported embedded JPEG of at least 640 pixels in Nikon SubIFDs")
}

fn single(entry: Entry, out: &Path, name: &str) -> Result<Value> {
    ensure!(
        entry
            .file
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("nef")),
        "Expected a .NEF original"
    );
    let mut f = File::open(&entry.file).context("Opening NEF original")?;
    let header = read_header(&mut f)?;
    let (jpeg, w, h) = best(&mut f, &header)?;
    let data = exif::Reader::new()
        .continue_on_error(true)
        .read_raw(header)
        .or_else(|e| e.distill_partial_result(|_| {}))
        .ok();
    let mut meta = data.as_ref().map(input::from_exif).unwrap_or_default();
    meta.apply(entry.metadata)?;
    let orientation = data
        .as_ref()
        .and_then(|d| d.get_field(exif::Tag::Orientation, exif::In::PRIMARY))
        .and_then(|field| field.value.get_uint(0))
        .filter(|n| (1..=8).contains(n))
        .unwrap_or(1);
    let mut target = File::create_new(out.join(name))?;
    // Preserve the camera's compressed pixels. Supply the missing IFD0 rotation
    // for both the browser and the inference decoder.
    if orientation != 1 {
        target.write_all(
            b"\xff\xd8\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0",
        )?;
        target.write_all(&[orientation as u8, 0, 0, 0, 0, 0, 0, 0])?;
        target.write_all(&jpeg[2..])?;
    } else {
        target.write_all(&jpeg)?;
    }
    Ok(json!({"file":name,"metadata":meta,"width":w,"height":h,"orientation":orientation}))
}

pub fn extract(out: PathBuf, entries: Vec<Entry>) -> Result<()> {
    fs::create_dir(&out).context("Create a fresh preview directory")?;
    let mut photos = vec![];
    let mut rows = vec![];
    for (i, entry) in entries.into_iter().enumerate() {
        let start = Instant::now();
        let id = entry.id.clone().unwrap_or_else(|| format!("nef-{i:06}"));
        let stream = entry.stream.clone();
        let mut row = match single(entry, &out, &format!("{i:06}.jpg")) {
            Ok(info) => {
                photos.push(json!({"id":id,"stream":stream,"file":info["file"],"metadata":info["metadata"]}));
                info
            }
            Err(e) => json!({"error":format!("{e:#}")}),
        };
        row["id"] = json!(id);
        row["extraction_ms"] = json!(crate::ms(start));
        rows.push(row);
    }
    fs::write(
        out.join("extraction.json"),
        serde_json::to_vec_pretty(&rows)?,
    )?;
    ensure!(
        !photos.is_empty(),
        "No usable NEF previews. See extraction.json"
    );
    fs::write(
        out.join("manifest.json"),
        serde_json::to_vec_pretty(&json!({"version":1,"photos":photos}))?,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};

    fn fixture() -> Vec<u8> {
        let mut bytes = vec![0; 128];
        bytes[..10].copy_from_slice(b"II*\0\x08\0\0\0\x02\0");
        bytes[10..22].copy_from_slice(b"\x12\x01\x03\0\x01\0\0\0\x06\0\0\0");
        bytes[22..34].copy_from_slice(b"\x4a\x01\x04\0\x02\0\0\0\x28\0\0\0");
        bytes[40..48].copy_from_slice(b"\x30\0\0\0\x50\0\0\0");
        for (dir, w) in [(48, 640), (80, 800)] {
            let start = bytes.len() as u32;
            JpegEncoder::new(&mut bytes)
                .encode(&vec![128; w * 8], w as u32, 8, ExtendedColorType::L8)
                .unwrap();
            let size = bytes.len() as u32 - start;
            bytes[dir] = 2;
            for (at, tag, n) in [(dir + 2, 513u16, start), (dir + 14, 514, size)] {
                bytes[at..at + 2].copy_from_slice(&tag.to_le_bytes());
                bytes[at + 2..at + 8].copy_from_slice(&[4, 0, 1, 0, 0, 0]);
                bytes[at + 8..at + 12].copy_from_slice(&n.to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn relocated_ifd_preserves_preview_and_orientation() -> Result<()> {
        let mut bytes = fixture();
        let dir = bytes[8..38].to_vec();
        bytes[8..38].fill(0);
        let root = 5 * 1024 * 1024u32;
        bytes[4..8].copy_from_slice(&root.to_le_bytes());
        bytes.resize(root as usize, 0);
        bytes.extend(dir);
        let mut file = Cursor::new(&bytes);
        let data = read_header(&mut file)?;
        assert_eq!(data.len(), 2 * 1024 * 1024 + 30);
        assert_eq!(best(&mut file, &data)?.1, 800);
        let meta = exif::Reader::new().read_raw(data)?;
        assert_eq!(
            meta.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
                .unwrap()
                .value
                .get_uint(0),
            Some(6)
        );
        bytes.pop();
        assert!(read_header(&mut Cursor::new(bytes)).is_err());
        Ok(())
    }

    #[test]
    fn largest_and_truncated_candidates() {
        let mut file = fixture();
        assert_eq!(best(&mut Cursor::new(&file), &file).unwrap().1, 800);
        file.pop();
        assert_eq!(best(&mut Cursor::new(&file), &file).unwrap().1, 640);
        file[30..34].fill(255);
        assert!(best(&mut Cursor::new(&file), &file).is_err());
        assert!(best(&mut Cursor::new([]), b"bad").is_err());
    }

    #[test]
    fn extraction_rotates_and_preserves_partial_batch() -> Result<()> {
        let base = std::env::temp_dir().join(format!("birdpipe-nef-{}", std::process::id()));
        fs::create_dir(&base)?;
        let nef = base.join("test.NEF");
        fs::write(&nef, fixture())?;
        let out = base.join("previews");
        extract(
            out.clone(),
            input::entries(None, &[base.join("missing.nef"), nef.clone()])?,
        )?;
        let img = crate::preprocess::decode(&out.join("000001.jpg"))?;
        assert_eq!((img.width(), img.height()), (8, 800));
        let photos = input::load(Some(&out.join("manifest.json")), &[], None)?;
        assert_eq!(photos.len(), 1);
        assert_eq!(photos[0].id, "nef-000001");
        assert_eq!(fs::read(nef)?, fixture());
        fs::remove_dir_all(base)?;
        Ok(())
    }
}
