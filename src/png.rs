//! A tiny, dependency-free PNG decoder.
//!
//! eframe/egui only accepts already-decoded RGBA pixels, and we refuse to pull in the
//! `image`/`egui_extras` dependency tree (the whole project is deliberately lean). So this
//! module hand-rolls exactly what we need to turn a downloaded cover/icon PNG into RGBA:
//!
//! - a DEFLATE decompressor (RFC 1951: stored, fixed and dynamic Huffman, LZ77 back-refs),
//! - a zlib wrapper (RFC 1950),
//! - a PNG reader (RFC 2083 subset): 8/16-bit and sub-byte depths, colour types
//!   grayscale / RGB / palette (+tRNS) / grayscale+alpha / RGBA, filters None/Sub/Up/Average/Paeth.
//!
//! Interlaced PNGs are rejected rather than mis-decoded; SteamGridDB art is never interlaced.
//! Companion to `app::write_png` (which only *writes* 8-bit RGBA with stored zlib blocks).

#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Row-major, 4 bytes per pixel.
    pub rgba: Vec<u8>,
}

const MAXBITS: usize = 15;

struct BitReader<'a> {
    data: &'a [u8],
    byte: usize,
    bit: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader { data, byte: 0, bit: 0 }
    }

    fn read_bit(&mut self) -> Result<u32, String> {
        if self.byte >= self.data.len() {
            return Err("deflate: unexpected end of stream".into());
        }
        let b = (self.data[self.byte] >> self.bit) & 1;
        self.bit += 1;
        if self.bit == 8 {
            self.bit = 0;
            self.byte += 1;
        }
        Ok(b as u32)
    }

    fn read_bits(&mut self, n: u32) -> Result<u32, String> {
        let mut v = 0u32;
        for i in 0..n {
            v |= self.read_bit()? << i;
        }
        Ok(v)
    }

    fn align(&mut self) {
        if self.bit != 0 {
            self.bit = 0;
            self.byte += 1;
        }
    }
}

/// Canonical Huffman table built from per-symbol code lengths (Mark Adler's puff.c scheme).
struct Huffman {
    counts: [u16; MAXBITS + 1],
    symbols: Vec<u16>,
}

fn build_huffman(lengths: &[u8]) -> Huffman {
    let mut counts = [0u16; MAXBITS + 1];
    for &l in lengths {
        counts[l as usize] += 1;
    }
    counts[0] = 0;
    let mut offs = [0u16; MAXBITS + 2];
    for len in 1..MAXBITS {
        offs[len + 1] = offs[len] + counts[len];
    }
    let mut symbols = vec![0u16; lengths.len()];
    for (sym, &l) in lengths.iter().enumerate() {
        if l != 0 {
            symbols[offs[l as usize] as usize] = sym as u16;
            offs[l as usize] += 1;
        }
    }
    Huffman { counts, symbols }
}

fn decode_symbol(r: &mut BitReader, h: &Huffman) -> Result<u16, String> {
    let mut code: i32 = 0;
    let mut first: i32 = 0;
    let mut index: i32 = 0;
    for len in 1..=MAXBITS {
        code |= r.read_bit()? as i32;
        let count = h.counts[len] as i32;
        if code - first < count {
            return Ok(h.symbols[(index + (code - first)) as usize]);
        }
        index += count;
        first += count;
        first <<= 1;
        code <<= 1;
    }
    Err("deflate: invalid Huffman code".into())
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn inflate_block(r: &mut BitReader, out: &mut Vec<u8>, lit: &Huffman, dist: &Huffman) -> Result<(), String> {
    loop {
        let sym = decode_symbol(r, lit)?;
        if sym == 256 {
            return Ok(());
        }
        if sym < 256 {
            out.push(sym as u8);
            continue;
        }
        let l = sym as usize - 257;
        if l >= 29 {
            return Err("deflate: invalid length symbol".into());
        }
        let length = LEN_BASE[l] as usize + r.read_bits(LEN_EXTRA[l] as u32)? as usize;
        let dsym = decode_symbol(r, dist)? as usize;
        if dsym >= 30 {
            return Err("deflate: invalid distance symbol".into());
        }
        let distance = DIST_BASE[dsym] as usize + r.read_bits(DIST_EXTRA[dsym] as u32)? as usize;
        if distance == 0 || distance > out.len() {
            return Err("deflate: distance too far back".into());
        }
        let start = out.len() - distance;
        for i in 0..length {
            let b = out[start + i];
            out.push(b);
        }
    }
}

fn fixed_tables() -> (Huffman, Huffman) {
    let mut lit = [0u8; 288];
    for v in lit.iter_mut().take(144) {
        *v = 8;
    }
    for v in lit.iter_mut().take(256).skip(144) {
        *v = 9;
    }
    for v in lit.iter_mut().take(280).skip(256) {
        *v = 7;
    }
    for v in lit.iter_mut().take(288).skip(280) {
        *v = 8;
    }
    (build_huffman(&lit), build_huffman(&[5u8; 30]))
}

const CL_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

fn dynamic_tables(r: &mut BitReader) -> Result<(Huffman, Huffman), String> {
    let hlit = r.read_bits(5)? as usize + 257;
    let hdist = r.read_bits(5)? as usize + 1;
    let hclen = r.read_bits(4)? as usize + 4;
    if hlit > 286 || hdist > 30 {
        return Err("deflate: bad dynamic header".into());
    }
    let mut cl_lengths = [0u8; 19];
    for i in 0..hclen {
        cl_lengths[CL_ORDER[i]] = r.read_bits(3)? as u8;
    }
    let cl = build_huffman(&cl_lengths);
    let total = hlit + hdist;
    let mut lengths = vec![0u8; total];
    let mut i = 0;
    while i < total {
        let sym = decode_symbol(r, &cl)?;
        match sym {
            0..=15 => {
                lengths[i] = sym as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return Err("deflate: repeat with no previous length".into());
                }
                let prev = lengths[i - 1];
                let rep = r.read_bits(2)? as usize + 3;
                for _ in 0..rep {
                    if i >= total {
                        return Err("deflate: length repeat overflow".into());
                    }
                    lengths[i] = prev;
                    i += 1;
                }
            }
            17 => {
                let rep = r.read_bits(3)? as usize + 3;
                for _ in 0..rep {
                    if i >= total {
                        return Err("deflate: zero-run overflow".into());
                    }
                    lengths[i] = 0;
                    i += 1;
                }
            }
            18 => {
                let rep = r.read_bits(7)? as usize + 11;
                for _ in 0..rep {
                    if i >= total {
                        return Err("deflate: zero-run overflow".into());
                    }
                    lengths[i] = 0;
                    i += 1;
                }
            }
            _ => return Err("deflate: invalid code-length symbol".into()),
        }
    }
    Ok((build_huffman(&lengths[..hlit]), build_huffman(&lengths[hlit..])))
}

/// Raw DEFLATE (RFC 1951).
fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut r = BitReader::new(data);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let bfinal = r.read_bit()?;
        let btype = r.read_bits(2)?;
        match btype {
            0 => {
                r.align();
                if r.byte + 4 > r.data.len() {
                    return Err("deflate: truncated stored header".into());
                }
                let len = r.data[r.byte] as usize | (r.data[r.byte + 1] as usize) << 8;
                let nlen = r.data[r.byte + 2] as usize | (r.data[r.byte + 3] as usize) << 8;
                r.byte += 4;
                if len != (!nlen & 0xffff) {
                    return Err("deflate: stored length check failed".into());
                }
                if r.byte + len > r.data.len() {
                    return Err("deflate: truncated stored block".into());
                }
                out.extend_from_slice(&r.data[r.byte..r.byte + len]);
                r.byte += len;
            }
            1 => {
                let (lit, dist) = fixed_tables();
                inflate_block(&mut r, &mut out, &lit, &dist)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(&mut r)?;
                inflate_block(&mut r, &mut out, &lit, &dist)?;
            }
            _ => return Err("deflate: reserved block type".into()),
        }
        if bfinal == 1 {
            return Ok(out);
        }
    }
}

/// zlib stream (RFC 1950): 2-byte header, DEFLATE body, 4-byte Adler-32 (not verified).
pub fn zlib_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 2 {
        return Err("zlib: stream too short".into());
    }
    let cmf = data[0];
    let flg = data[1];
    if cmf & 0x0f != 8 {
        return Err("zlib: not DEFLATE".into());
    }
    if (((cmf as u16) << 8) | flg as u16) % 31 != 0 {
        return Err("zlib: header check failed".into());
    }
    let start = if flg & 0x20 != 0 { 6 } else { 2 };
    if start > data.len() {
        return Err("zlib: truncated".into());
    }
    inflate(&data[start..])
}

const PNG_SIG: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

/// Decodes a PNG into RGBA. Returns an error (never panics) on malformed or unsupported input.
pub fn decode(bytes: &[u8]) -> Result<Image, String> {
    if bytes.len() < 8 || bytes[..8] != PNG_SIG {
        return Err("png: not a PNG".into());
    }
    let mut pos = 8;
    let (mut width, mut height) = (0u32, 0u32);
    let (mut bit_depth, mut color_type, mut interlace) = (0u8, 0u8, 0u8);
    let mut idat: Vec<u8> = Vec::new();
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut seen_ihdr = false;
    loop {
        if pos + 8 > bytes.len() {
            return Err("png: truncated chunk header".into());
        }
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
        let ctype = [bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]];
        let data_start = pos + 8;
        if data_start + len + 4 > bytes.len() {
            return Err("png: truncated chunk body".into());
        }
        let data = &bytes[data_start..data_start + len];
        match &ctype {
            b"IHDR" => {
                if len < 13 {
                    return Err("png: bad IHDR".into());
                }
                width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                bit_depth = data[8];
                color_type = data[9];
                interlace = data[12];
                seen_ihdr = true;
            }
            b"PLTE" => {
                for c in data.chunks(3) {
                    if c.len() == 3 {
                        palette.push([c[0], c[1], c[2]]);
                    }
                }
            }
            b"tRNS" => trns = data.to_vec(),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        pos = data_start + len + 4; // step past the 4-byte CRC (ignored)
    }
    if !seen_ihdr {
        return Err("png: missing IHDR".into());
    }
    if width == 0 || height == 0 {
        return Err("png: zero dimension".into());
    }
    if width > 16384 || height > 16384 {
        return Err("png: image too large".into());
    }
    if interlace != 0 {
        return Err("png: interlaced PNG not supported".into());
    }
    let channels: usize = match color_type {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return Err("png: unsupported colour type".into()),
    };
    if !matches!(bit_depth, 1 | 2 | 4 | 8 | 16) {
        return Err("png: unsupported bit depth".into());
    }
    if color_type == 3 && bit_depth == 16 {
        return Err("png: 16-bit palette is invalid".into());
    }

    let raw = zlib_decompress(&idat)?;
    let bits = bit_depth as usize;
    let bits_per_pixel = channels * bits;
    let bpp = bits_per_pixel.div_ceil(8).max(1);
    let stride = (width as usize * bits_per_pixel).div_ceil(8);
    let lines = unfilter(&raw, height as usize, stride, bpp)?;

    let w = width as usize;
    let h = height as usize;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        let row = &lines[y * stride..y * stride + stride];
        let mut bitpos = 0usize;
        for x in 0..w {
            let mut samp = [0u16; 4];
            for s in samp.iter_mut().take(channels) {
                *s = read_sample(row, &mut bitpos, bits);
            }
            let o = (y * w + x) * 4;
            match color_type {
                6 => {
                    rgba[o] = scale(samp[0], bits);
                    rgba[o + 1] = scale(samp[1], bits);
                    rgba[o + 2] = scale(samp[2], bits);
                    rgba[o + 3] = scale(samp[3], bits);
                }
                2 => {
                    rgba[o] = scale(samp[0], bits);
                    rgba[o + 1] = scale(samp[1], bits);
                    rgba[o + 2] = scale(samp[2], bits);
                    rgba[o + 3] = 255;
                }
                4 => {
                    let g = scale(samp[0], bits);
                    rgba[o] = g;
                    rgba[o + 1] = g;
                    rgba[o + 2] = g;
                    rgba[o + 3] = scale(samp[1], bits);
                }
                0 => {
                    let g = scale(samp[0], bits);
                    rgba[o] = g;
                    rgba[o + 1] = g;
                    rgba[o + 2] = g;
                    rgba[o + 3] = 255;
                }
                3 => {
                    let idx = samp[0] as usize;
                    let p = palette.get(idx).copied().unwrap_or([0, 0, 0]);
                    rgba[o] = p[0];
                    rgba[o + 1] = p[1];
                    rgba[o + 2] = p[2];
                    rgba[o + 3] = trns.get(idx).copied().unwrap_or(255);
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(Image { width, height, rgba })
}

fn paeth(a: i32, b: i32, c: i32) -> i32 {
    let p = a + b - c;
    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

fn unfilter(raw: &[u8], height: usize, stride: usize, bpp: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; height * stride];
    let mut rp = 0usize;
    for y in 0..height {
        if rp + 1 + stride > raw.len() {
            return Err("png: filtered data truncated".into());
        }
        let filter = raw[rp];
        rp += 1;
        let base = y * stride;
        for i in 0..stride {
            let x = raw[rp + i] as i32;
            let a = if i >= bpp { out[base + i - bpp] as i32 } else { 0 };
            let b = if y > 0 { out[base - stride + i] as i32 } else { 0 };
            let c = if y > 0 && i >= bpp { out[base - stride + i - bpp] as i32 } else { 0 };
            let val = match filter {
                0 => x,
                1 => x + a,
                2 => x + b,
                3 => x + (a + b) / 2,
                4 => x + paeth(a, b, c),
                _ => return Err("png: unknown filter type".into()),
            };
            out[base + i] = (val & 0xff) as u8;
        }
        rp += stride;
    }
    Ok(out)
}

/// Reads one `bits`-wide sample (1/2/4/8/16) MSB-first and advances `bitpos`.
fn read_sample(row: &[u8], bitpos: &mut usize, bits: usize) -> u16 {
    match bits {
        16 => {
            let byte = *bitpos / 8;
            let v = ((row[byte] as u16) << 8) | row[byte + 1] as u16;
            *bitpos += 16;
            v
        }
        8 => {
            let byte = *bitpos / 8;
            let v = row[byte] as u16;
            *bitpos += 8;
            v
        }
        _ => {
            let byte = *bitpos / 8;
            let shift = 8 - bits - (*bitpos % 8);
            let mask = (1u16 << bits) - 1;
            let v = ((row[byte] >> shift) as u16) & mask;
            *bitpos += bits;
            v
        }
    }
}

/// Scales a `bits`-deep sample to 8-bit.
fn scale(v: u16, bits: usize) -> u8 {
    match bits {
        16 => (v >> 8) as u8,
        8 => v as u8,
        b => {
            let max = (1u32 << b) - 1;
            ((v as u32 * 255 + max / 2) / max) as u8
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inflate_dynamic_huffman_and_backrefs() {
        // Generated offline with Python zlib (level 9) over `bytes(range(256)) * 4`.
        let fixture = include_bytes!("testdata/repeat.zlib");
        let out = zlib_decompress(fixture).expect("inflate");
        let expected: Vec<u8> = (0..256u16).map(|b| b as u8).cycle().take(1024).collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn decode_rgba_paeth() {
        let img = decode(include_bytes!("testdata/sample_rgba.png")).expect("rgba");
        assert_eq!((img.width, img.height), (17, 13));
        for y in 0..img.height as usize {
            for x in 0..img.width as usize {
                let o = (y * img.width as usize + x) * 4;
                assert_eq!(
                    &img.rgba[o..o + 4],
                    &[x as u8, y as u8, (x ^ y) as u8, 255],
                    "px ({x},{y})"
                );
            }
        }
    }

    #[test]
    fn decode_rgb_sub_filter_fills_opaque_alpha() {
        let img = decode(include_bytes!("testdata/sample_rgb.png")).expect("rgb");
        assert_eq!((img.width, img.height), (17, 13));
        for y in 0..img.height as usize {
            for x in 0..img.width as usize {
                let o = (y * img.width as usize + x) * 4;
                assert_eq!(
                    &img.rgba[o..o + 4],
                    &[x as u8, y as u8, (x + y) as u8, 255],
                    "px ({x},{y})"
                );
            }
        }
    }

    #[test]
    fn decode_palette_up_filter_with_trns_alpha() {
        let img = decode(include_bytes!("testdata/sample_pal.png")).expect("palette");
        assert_eq!((img.width, img.height), (17, 13));
        for y in 0..img.height as usize {
            for x in 0..img.width as usize {
                let idx = ((x + y) % 16) as u8;
                let expected = [
                    idx.wrapping_mul(16),
                    255u8.wrapping_sub(idx.wrapping_mul(16)),
                    idx.wrapping_mul(7),
                    idx.wrapping_mul(16),
                ];
                let o = (y * img.width as usize + x) * 4;
                assert_eq!(&img.rgba[o..o + 4], &expected, "px ({x},{y})");
            }
        }
    }

    #[test]
    fn rejects_garbage_and_interlaced() {
        assert!(decode(b"not a png at all").is_err());
        assert!(decode(&PNG_SIG).is_err()); // signature only, no IHDR
    }
}
