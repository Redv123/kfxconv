//! Lossless reduction of a baseline JPEG to its luma component: the entropy-coded
//! scan is decoded to symbols and written back without chroma, under Huffman
//! tables fitted to the image. The quantized luma coefficients are carried over
//! untouched, so every luma sample decodes as before.

use super::jpeg::JFIF_APP0;

/// Which JPEGs [`to_luma`] reduces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chroma {
    /// Only one whose chroma coefficients are all zero: the picture is unchanged.
    MustBeNeutral,
    /// Any, dropping the color it holds. Y is BT.601 luma, what `to_luma8`-style
    /// conversions compute from the pixels.
    Discard,
}

/// Rewrite a baseline YCbCr or grayscale JPEG as a one-component JPEG. `None`
/// for color `chroma` protects, and for anything outside 8-bit baseline
/// single-scan (progressive, CMYK, RGB-coded, truncated).
pub(crate) fn to_luma(data: &[u8], chroma: Chroma) -> Option<Vec<u8>> {
    let header = Header::parse(data)?;
    let scan = decode_scan(&header, &data[header.scan_start..], chroma)?;
    write_luma(&header, &scan)
}

struct Component {
    id: u8,
    h: usize,
    v: usize,
    quant: usize,
    dc: usize,
    ac: usize,
}

struct Header {
    width: usize,
    height: usize,
    components: Vec<Component>,
    /// DQT payloads by table id: the precision nibble, then the table bytes.
    quant: [Option<(u8, Vec<u8>)>; 4],
    dc: [Option<Decoder>; 4],
    ac: [Option<Decoder>; 4],
    restart_interval: usize,
    scan_start: usize,
}

impl Header {
    fn parse(data: &[u8]) -> Option<Self> {
        if !data.starts_with(&[0xFF, 0xD8]) {
            return None;
        }
        let mut header = Header {
            width: 0,
            height: 0,
            components: Vec::new(),
            quant: Default::default(),
            dc: Default::default(),
            ac: Default::default(),
            restart_interval: 0,
            scan_start: 0,
        };
        let mut jfif = false;
        let mut adobe_transform = None;
        let mut i = 2;
        loop {
            if *data.get(i)? != 0xFF {
                return None;
            }
            while *data.get(i)? == 0xFF {
                i += 1;
            }
            let marker = data[i];
            i += 1;
            let len = usize::from(u16::from_be_bytes([*data.get(i)?, *data.get(i + 1)?]));
            let seg = data.get(i + 2..i + len.max(2))?;
            i += len.max(2);
            match marker {
                0xE0 if seg.starts_with(b"JFIF\0") => jfif = true,
                0xEE if seg.starts_with(b"Adobe") => adobe_transform = seg.get(11).copied(),
                0xDB => header.read_quant(seg)?,
                0xC4 => header.read_huffman(seg)?,
                0xDD => {
                    header.restart_interval =
                        usize::from(u16::from_be_bytes([*seg.first()?, *seg.get(1)?]));
                }
                0xC0 | 0xC1 if header.components.is_empty() => header.read_frame(seg)?,
                0xC0..=0xCF => return None,
                0xDA => {
                    header.read_scan(seg)?;
                    header.scan_start = i;
                    break;
                }
                0xD9 => return None,
                _ => {}
            }
        }
        // The color space libjpeg infers: JFIF means YCbCr, then the Adobe
        // transform decides, then component ids spelling "RGB".
        let ids: Vec<u8> = header.components.iter().map(|c| c.id).collect();
        let rgb = !jfif && adobe_transform.map_or(ids == *b"RGB", |t| t == 0);
        (ids.len() == 1 || (ids.len() == 3 && !rgb)).then_some(header)
    }

    fn read_quant(&mut self, mut seg: &[u8]) -> Option<()> {
        while let Some((&pq_tq, rest)) = seg.split_first() {
            let (precision, id) = (pq_tq >> 4, usize::from(pq_tq & 15));
            let len = if precision == 0 { 64 } else { 128 };
            *self.quant.get_mut(id)? = Some((precision, rest.get(..len)?.to_vec()));
            seg = &rest[len..];
        }
        Some(())
    }

    fn read_huffman(&mut self, mut seg: &[u8]) -> Option<()> {
        while let Some((&tc_th, rest)) = seg.split_first() {
            let counts: [u8; 16] = rest.get(..16)?.try_into().ok()?;
            let total = counts.iter().map(|&n| usize::from(n)).sum::<usize>();
            let symbols = rest.get(16..16 + total)?;
            let tables = match tc_th >> 4 {
                0 => &mut self.dc,
                1 => &mut self.ac,
                _ => return None,
            };
            *tables.get_mut(usize::from(tc_th & 15))? = Some(Decoder::new(&counts, symbols)?);
            seg = &rest[16 + total..];
        }
        Some(())
    }

    fn read_frame(&mut self, seg: &[u8]) -> Option<()> {
        let &[8, h1, h0, w1, w0, n, ref specs @ ..] = seg else {
            return None;
        };
        self.height = usize::from(u16::from_be_bytes([h1, h0]));
        self.width = usize::from(u16::from_be_bytes([w1, w0]));
        if self.width == 0 || self.height == 0 || specs.len() != usize::from(n) * 3 {
            return None;
        }
        for spec in specs.chunks_exact(3) {
            let (h, v) = (usize::from(spec[1] >> 4), usize::from(spec[1] & 15));
            if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
                return None;
            }
            self.components.push(Component {
                id: spec[0],
                h,
                v,
                quant: usize::from(spec[2]),
                dc: 0,
                ac: 0,
            });
        }
        // Luma is at full resolution in every ordinary file; a subsampled one
        // has a sample grid of its own.
        let first = self.components.first()?;
        let full = self
            .components
            .iter()
            .all(|c| c.h <= first.h && c.v <= first.v);
        full.then_some(())
    }

    fn read_scan(&mut self, seg: &[u8]) -> Option<()> {
        let (&n, rest) = seg.split_first()?;
        if usize::from(n) != self.components.len() || rest.len() != usize::from(n) * 2 + 3 {
            return None;
        }
        for (c, spec) in self.components.iter_mut().zip(rest.chunks_exact(2)) {
            if spec[0] != c.id {
                return None;
            }
            (c.dc, c.ac) = (usize::from(spec[1] >> 4), usize::from(spec[1] & 15));
        }
        Some(())
    }
}

/// A canonical Huffman table, read one code length at a time.
struct Decoder {
    /// Per code length 1–16: first code, number of codes, index of its first symbol.
    lengths: [(u32, u32, usize); 16],
    symbols: Vec<u8>,
}

impl Decoder {
    fn new(counts: &[u8; 16], symbols: &[u8]) -> Option<Self> {
        let mut lengths = [(0, 0, 0); 16];
        let (mut code, mut index) = (0u32, 0usize);
        for (bits, (&n, slot)) in counts.iter().zip(&mut lengths).enumerate() {
            *slot = (code, u32::from(n), index);
            code += u32::from(n);
            index += usize::from(n);
            if code > 1 << (bits + 1) {
                return None;
            }
            code <<= 1;
        }
        Some(Self {
            lengths,
            symbols: symbols.to_vec(),
        })
    }

    fn read(&self, bits: &mut BitReader) -> Option<u8> {
        let mut code = 0;
        for &(first, count, index) in &self.lengths {
            code = code << 1 | bits.read(1)?;
            if code >= first && code - first < count {
                return Some(self.symbols[index + (code - first) as usize]);
            }
        }
        None
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    acc: u32,
    available: u32,
}

impl BitReader<'_> {
    /// The next `n` ≤ 16 bits; `None` where the scan ends or a marker cuts it.
    fn read(&mut self, n: u32) -> Option<u32> {
        while self.available < n {
            let byte = *self.data.get(self.pos)?;
            self.pos += 1;
            if byte == 0xFF {
                if *self.data.get(self.pos)? != 0 {
                    return None;
                }
                self.pos += 1;
            }
            self.acc = self.acc << 8 | u32::from(byte);
            self.available += 8;
        }
        self.available -= n;
        Some(self.acc >> self.available & ((1 << n) - 1))
    }

    /// Step over the restart marker due here, dropping the padding bits before it.
    fn restart(&mut self) -> Option<()> {
        self.available = 0;
        while self.data.get(self.pos..self.pos + 2)? == [0xFF, 0xFF] {
            self.pos += 1;
        }
        let marker = self.data.get(self.pos..self.pos + 2)?;
        (marker[0] == 0xFF && (0xD0..=0xD7).contains(&marker[1])).then(|| self.pos += 2)
    }
}

/// One luma block: its absolute DC level and its range of [`Scan::ac`].
#[derive(Clone, Copy, Default)]
struct Block {
    dc: i32,
    ac: (usize, usize),
}

struct Scan {
    /// Luma blocks in raster order, `stride` to a row, MCU padding included.
    blocks: Vec<Block>,
    stride: usize,
    /// AC run/size symbols with the raw magnitude bits after each.
    ac: Vec<(u8, u16)>,
}

fn decode_scan(header: &Header, data: &[u8], chroma: Chroma) -> Option<Scan> {
    let single = header.components.len() == 1;
    // A one-component scan is not interleaved: its MCU is one block whatever
    // sampling factors the frame states.
    let sampling = |c: &Component| if single { (1, 1) } else { (c.h, c.v) };
    let (h, v) = sampling(&header.components[0]);
    let mcus_x = header.width.div_ceil(8 * h);
    let mcus_y = header.height.div_ceil(8 * v);
    let stride = mcus_x * h;
    let count = stride * mcus_y * v;
    // A block takes at least two bits, bounding the allocation by the input.
    if count > data.len().saturating_mul(4) {
        return None;
    }
    let mut scan = Scan {
        blocks: vec![Block::default(); count],
        stride,
        ac: Vec::new(),
    };
    let tables = header
        .components
        .iter()
        .map(|c| {
            let dc = header.dc.get(c.dc)?.as_ref()?;
            Some((sampling(c), dc, header.ac.get(c.ac)?.as_ref()?))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut bits = BitReader {
        data,
        pos: 0,
        acc: 0,
        available: 0,
    };
    let mut dc_level = [0i32; 3];
    for mcu in 0..mcus_x * mcus_y {
        if header.restart_interval > 0 && mcu > 0 && mcu % header.restart_interval == 0 {
            bits.restart()?;
            dc_level = [0; 3];
        }
        for (ci, &((ch, cv), dc, ac)) in tables.iter().enumerate() {
            for by in 0..cv {
                for bx in 0..ch {
                    let size = u32::from(dc.read(&mut bits)?);
                    if size > 11 {
                        return None;
                    }
                    dc_level[ci] += extend(bits.read(size)?, size);
                    if dc_level[ci].abs() > 1 << 15 {
                        return None;
                    }
                    let start = scan.ac.len();
                    let mut k = 1;
                    while k < 64 {
                        let symbol = ac.read(&mut bits)?;
                        let (run, size) = (usize::from(symbol >> 4), u32::from(symbol & 15));
                        let magnitude = bits.read(size)? as u16;
                        if ci == 0 {
                            scan.ac.push((symbol, magnitude));
                        } else if size > 0 && chroma == Chroma::MustBeNeutral {
                            return None;
                        }
                        match (run, size) {
                            (15, 0) => k += 16,
                            (_, 0) => break,
                            _ => k += run + 1,
                        }
                    }
                    if k > 64 {
                        return None;
                    }
                    if ci == 0 {
                        let x = mcu % mcus_x * h + bx;
                        let y = mcu / mcus_x * v + by;
                        scan.blocks[y * stride + x] = Block {
                            dc: dc_level[0],
                            ac: (start, scan.ac.len()),
                        };
                    } else if dc_level[ci] != 0 && chroma == Chroma::MustBeNeutral {
                        return None;
                    }
                }
            }
        }
    }
    Some(scan)
}

/// The signed value of `size` magnitude bits (T.81 F.2.2.1 EXTEND).
fn extend(bits: u32, size: u32) -> i32 {
    if size > 0 && bits < 1 << (size - 1) {
        bits as i32 - (1 << size) + 1
    } else {
        bits as i32
    }
}

fn write_luma(header: &Header, scan: &Scan) -> Option<Vec<u8>> {
    // Blocks inside the picture alone: a one-component scan pads to 8 pixels.
    let blocks_x = header.width.div_ceil(8);
    let blocks_y = header.height.div_ceil(8);
    let rows = scan.blocks.chunks_exact(scan.stride).take(blocks_y);
    let blocks: Vec<Block> = rows.flat_map(|row| &row[..blocks_x]).copied().collect();

    let mut level = 0;
    let mut dc = Vec::with_capacity(blocks.len());
    let (mut dc_freq, mut ac_freq) = ([0u32; 256], [0u32; 256]);
    for block in &blocks {
        let diff = block.dc - level;
        level = block.dc;
        let size = 32 - diff.unsigned_abs().leading_zeros();
        if size > 11 {
            return None;
        }
        let magnitude = if diff < 0 {
            diff + (1 << size) - 1
        } else {
            diff
        };
        dc.push((size as u8, magnitude as u16));
        dc_freq[size as usize] += 1;
        for &(symbol, _) in &scan.ac[block.ac.0..block.ac.1] {
            ac_freq[usize::from(symbol)] += 1;
        }
    }
    let (dc_table, ac_table) = (Encoder::fitted(&dc_freq), Encoder::fitted(&ac_freq));

    let (precision, quant) = header
        .quant
        .get(header.components[0].quant)
        .and_then(Option::as_ref)?;
    let mut out = vec![0xFF, 0xD8];
    out.extend_from_slice(&JFIF_APP0);
    segment(&mut out, 0xDB, &[&[precision << 4], quant]);
    let [h1, h0] = (header.height as u16).to_be_bytes();
    let [w1, w0] = (header.width as u16).to_be_bytes();
    // Baseline SOF0 allows 8-bit quantizers only.
    let frame = if *precision == 0 { 0xC0 } else { 0xC1 };
    segment(&mut out, frame, &[&[8, h1, h0, w1, w0, 1, 1, 0x11, 0]]);
    segment(
        &mut out,
        0xC4,
        &[&[0x00], &dc_table.counts, &dc_table.symbols],
    );
    segment(
        &mut out,
        0xC4,
        &[&[0x10], &ac_table.counts, &ac_table.symbols],
    );
    segment(&mut out, 0xDA, &[&[1, 1, 0x00, 0, 63, 0]]);

    let mut bits = BitWriter {
        out,
        acc: 0,
        pending: 0,
    };
    for (block, &(size, magnitude)) in blocks.iter().zip(&dc) {
        dc_table.write(&mut bits, size, magnitude, u32::from(size));
        for &(symbol, magnitude) in &scan.ac[block.ac.0..block.ac.1] {
            ac_table.write(&mut bits, symbol, magnitude, u32::from(symbol & 15));
        }
    }
    Some(bits.finish())
}

fn segment(out: &mut Vec<u8>, marker: u8, parts: &[&[u8]]) {
    let len = 2 + parts.iter().map(|p| p.len()).sum::<usize>();
    out.extend_from_slice(&[0xFF, marker]);
    out.extend_from_slice(&(len as u16).to_be_bytes());
    parts.iter().for_each(|p| out.extend_from_slice(p));
}

struct Encoder {
    counts: [u8; 16],
    symbols: Vec<u8>,
    /// `(code, length)` by symbol.
    codes: [(u32, u32); 256],
}

impl Encoder {
    /// The optimal table for `freq`, codes capped at 16 bits (T.81 K.2).
    fn fitted(freq: &[u32; 256]) -> Self {
        // A 257th symbol takes the all-ones code, which JPEG reserves.
        let mut weight = [0u64; 257];
        for (w, &f) in weight.iter_mut().zip(freq) {
            *w = u64::from(f);
        }
        weight[256] = 1;
        let mut size = [0usize; 257];
        let mut group: Vec<Vec<usize>> = (0..257).map(|s| vec![s]).collect();
        loop {
            // The two lightest trees; ties go to the larger symbol, which leaves
            // the reserved one with a longest code.
            let mut live: Vec<usize> = (0..257).filter(|&s| weight[s] > 0).collect();
            if live.len() < 2 {
                break;
            }
            live.sort_by_key(|&s| (weight[s], std::cmp::Reverse(s)));
            let (a, b) = (live[0], live[1]);
            weight[a] += std::mem::take(&mut weight[b]);
            let merged = std::mem::take(&mut group[b]);
            group[a].extend(merged);
            group[a].iter().for_each(|&s| size[s] += 1);
        }
        let mut lengths = [0usize; 258];
        size.iter()
            .filter(|&&s| s > 0)
            .for_each(|&s| lengths[s] += 1);
        for i in (17..lengths.len()).rev() {
            while lengths[i] > 0 {
                let mut j = i - 2;
                while lengths[j] == 0 {
                    j -= 1;
                }
                lengths[i] -= 2;
                lengths[i - 1] += 1;
                lengths[j + 1] += 2;
                lengths[j] -= 1;
            }
        }
        if let Some(longest) = (1..=16).rev().find(|&i| lengths[i] > 0) {
            lengths[longest] -= 1;
        }

        let mut symbols: Vec<u8> = (0..=255).filter(|&s| freq[usize::from(s)] > 0).collect();
        symbols.sort_by_key(|&s| (size[usize::from(s)], s));
        let counts: [u8; 16] = std::array::from_fn(|i| lengths[i + 1] as u8);
        let mut codes = [(0, 0); 256];
        let (mut code, mut next) = (0, symbols.iter());
        for (i, &n) in counts.iter().enumerate() {
            for &symbol in next.by_ref().take(usize::from(n)) {
                codes[usize::from(symbol)] = (code, i as u32 + 1);
                code += 1;
            }
            code <<= 1;
        }
        Self {
            counts,
            symbols,
            codes,
        }
    }

    fn write(&self, bits: &mut BitWriter, symbol: u8, magnitude: u16, size: u32) {
        let (code, length) = self.codes[usize::from(symbol)];
        bits.write(code, length);
        bits.write(u32::from(magnitude), size);
    }
}

struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    pending: u32,
}

impl BitWriter {
    fn write(&mut self, value: u32, n: u32) {
        self.acc = self.acc << n | value;
        self.pending += n;
        while self.pending >= 8 {
            self.pending -= 8;
            let byte = (self.acc >> self.pending) as u8;
            self.out.push(byte);
            if byte == 0xFF {
                self.out.push(0);
            }
        }
    }

    /// Pad the last byte with ones and close the image.
    fn finish(mut self) -> Vec<u8> {
        let padding = (8 - self.pending % 8) % 8;
        self.write((1 << padding) - 1, padding);
        self.out.extend_from_slice(&[0xFF, 0xD9]);
        self.out
    }
}
