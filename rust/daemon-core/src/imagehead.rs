//! A picture's kind and size from its first bytes, without decoding it: PNG, JPEG, GIF, WebP and
//! an MP4's video.

use std::io::{self, Read, Seek, SeekFrom};

/// The most read of an MP4's index: an hour's is a few megabytes.
const INDEX_MOST: u64 = 64 << 20;

/// What data is, by its first bytes: image/png, image/jpeg, image/gif, image/webp, video/mp4, or None.
pub(crate) fn mime_of(data: &[u8]) -> Option<&'static str> {
    const KINDS: &[(&[u8], &str)] = &[
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
    ];
    if let Some((_, mime)) = KINDS.iter().find(|(head, _)| data.starts_with(head)) {
        return Some(mime);
    }
    if data.get(..4) == Some(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    if data.len() >= 12 && &data[4..8] == b"ftyp" {
        return Some("video/mp4");
    }
    None
}

fn be16(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes(
        d.get(i..i + 2)?.try_into().ok()?,
    )))
}
fn le16(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes(
        d.get(i..i + 2)?.try_into().ok()?,
    )))
}
fn be32(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_be_bytes(d.get(i..i + 4)?.try_into().ok()?))
}
fn le24(d: &[u8], i: usize) -> Option<u32> {
    let b = d.get(i..i + 3)?;
    Some(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
}

/// (width, height) a picture's header says, or None.
pub(crate) fn size_of(data: &[u8], mime: &str) -> Option<(u32, u32)> {
    match mime {
        "image/png" if data.get(12..16) == Some(b"IHDR") => {
            Some((be32(data, 16)?, be32(data, 20)?))
        }
        "image/gif" => Some((le16(data, 6)?, le16(data, 8)?)),
        "image/jpeg" => {
            let mut i = 2;
            while i + 9 < data.len() {
                if data[i] != 0xFF {
                    i += 1;
                    continue;
                }
                let marker = data[i + 1];
                if marker == 0xFF {
                    i += 1;
                    continue;
                }
                if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
                    return Some((be16(data, i + 7)?, be16(data, i + 5)?));
                }
                i += 2 + be16(data, i + 2)? as usize;
            }
            None
        }
        "image/webp" => match data.get(12..16)? {
            b"VP8X" => Some((le24(data, 24)? + 1, le24(data, 27)? + 1)),
            b"VP8 " => Some((le16(data, 26)? & 0x3FFF, le16(data, 28)? & 0x3FFF)),
            b"VP8L" => {
                let b = u32::from_le_bytes(data.get(21..25)?.try_into().ok()?);
                Some(((b & 0x3FFF) + 1, ((b >> 14) & 0x3FFF) + 1))
            }
            _ => None,
        },
        "video/mp4" => mp4_size(data),
        _ => None,
    }
}

/// An MP4's boxes from start to end: (type, where its insides start, where it ends).
fn boxes(data: &[u8], start: usize, end: usize) -> Vec<([u8; 4], usize, usize)> {
    let mut out = Vec::new();
    let mut i = start;
    while i + 8 <= end {
        let Some(mut size) = be32(data, i).map(|s| s as u64) else {
            break;
        };
        let kind: [u8; 4] = data[i + 4..i + 8].try_into().unwrap();
        let mut head = 8;
        if size == 1 {
            let Some(big) = data.get(i + 8..i + 16) else {
                break;
            };
            size = u64::from_be_bytes(big.try_into().unwrap());
            head = 16;
        } else if size == 0 {
            size = (end - i) as u64;
        }
        if size < head as u64 {
            break;
        }
        let stop = (i as u64).saturating_add(size).min(end as u64) as usize;
        out.push((kind, i + head, stop));
        i = (i as u64).saturating_add(size).min(usize::MAX as u64) as usize;
    }
    out
}

/// mp4_size of a file, of which only its boxes' heads and its index (moov, wherever it is) are read.
pub(crate) fn mp4_shape(file: &mut (impl Read + Seek), size: u64) -> io::Result<Option<(u32, u32)>> {
    let mut at = 0;
    // (each box's head, up to its index)
    while at + 8 <= size {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at))?;
        let had = if at + 16 <= size { 16 } else { 8 };
        file.read_exact(&mut head[..had])?;
        let long = match u32::from_be_bytes(head[..4].try_into().expect("4")) {
            0 => size - at,
            1 if had == 16 => u64::from_be_bytes(head[8..].try_into().expect("8")),
            n => u64::from(n),
        };
        if long < 8 { break; }
        if &head[4..8] == b"moov" {
            let mut index = Vec::new();
            file.seek(SeekFrom::Start(at))?;
            file.take(long.min(INDEX_MOST)).read_to_end(&mut index)?;
            return Ok(mp4_size(&index));
        }
        at = at.saturating_add(long);
    }
    Ok(None)
}

/// (width, height) an MP4's video is shown at: its first track with a size, turned a quarter as its matrix says.
fn mp4_size(data: &[u8]) -> Option<(u32, u32)> {
    for (kind, at, end) in boxes(data, 0, data.len()) {
        if &kind != b"moov" {
            continue;
        }
        for (trak, t_at, t_end) in boxes(data, at, end) {
            if &trak != b"trak" {
                continue;
            }
            for (bx, b_at, _) in boxes(data, t_at, t_end) {
                if &bx != b"tkhd" {
                    continue;
                }
                let m = b_at + if *data.get(b_at)? == 1 { 52 } else { 40 };
                let a = be32(data, m)? as i32;
                let b = be32(data, m + 4)? as i32;
                let (w, h) = (be32(data, m + 36)? >> 16, be32(data, m + 40)? >> 16);
                if w != 0 && h != 0 {
                    return Some(if a == 0 && b != 0 { (h, w) } else { (w, h) });
                }
            }
        }
    }
    None
}
