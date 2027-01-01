//! Pure-Rust ISO/IEC 18004 QR Code encoder (Byte mode, ECC Level L, Versions 1..=10)
//! for rendering scannable login QR matrices directly on `UiCanvas` with zero extra crates.

/// Rendered QR matrix where `modules[y * size + x] == true` denotes a dark module.
#[derive(Debug, Clone)]
pub struct QrMatrix {
    pub size: usize,
    pub modules: Vec<bool>,
}

impl QrMatrix {
    #[inline]
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        self.modules.get(y * self.size + x).copied().unwrap_or(false)
    }
}

/// Version metadata for ECC Level L (versions 1..=10, byte mode).
struct VersionSpec {
    version: usize,
    data_codewords: usize,
    ec_per_block: usize,
    num_blocks: usize,
    alignments: &'static [usize],
}

const VERSION_SPECS: &[VersionSpec] = &[
    VersionSpec { version: 1, data_codewords: 19, ec_per_block: 7, num_blocks: 1, alignments: &[] },
    VersionSpec { version: 2, data_codewords: 34, ec_per_block: 10, num_blocks: 1, alignments: &[6, 18] },
    VersionSpec { version: 3, data_codewords: 55, ec_per_block: 15, num_blocks: 1, alignments: &[6, 22] },
    VersionSpec { version: 4, data_codewords: 80, ec_per_block: 20, num_blocks: 1, alignments: &[6, 26] },
    VersionSpec { version: 5, data_codewords: 108, ec_per_block: 26, num_blocks: 1, alignments: &[6, 30] },
    VersionSpec { version: 6, data_codewords: 136, ec_per_block: 18, num_blocks: 2, alignments: &[6, 34] },
    VersionSpec { version: 7, data_codewords: 156, ec_per_block: 20, num_blocks: 2, alignments: &[6, 22, 38] },
    VersionSpec { version: 8, data_codewords: 194, ec_per_block: 24, num_blocks: 2, alignments: &[6, 24, 42] },
    VersionSpec { version: 9, data_codewords: 232, ec_per_block: 30, num_blocks: 2, alignments: &[6, 26, 46] },
    VersionSpec { version: 10, data_codewords: 274, ec_per_block: 18, num_blocks: 4, alignments: &[6, 28, 50] },
];

/// Encode a UTF-8 string (such as a NetEase/QQ/Kugou login URL) into a scannable QR matrix.
pub fn encode_qr(text: &str) -> Option<QrMatrix> {
    let bytes = text.as_bytes();
    let spec = VERSION_SPECS.iter().find(|s| {
        let len_bits = if s.version <= 9 { 8 } else { 16 };
        let needed_bits = 4 + len_bits + bytes.len() * 8;
        needed_bits <= s.data_codewords * 8
    })?;

    // 1. Build bit stream (Byte mode 0100 + length + payload + terminator + pad bytes)
    let mut bits = Vec::with_capacity(spec.data_codewords * 8);
    push_bits(&mut bits, 0b0100, 4);
    let len_bits = if spec.version <= 9 { 8 } else { 16 };
    push_bits(&mut bits, bytes.len() as u32, len_bits);
    for &b in bytes {
        push_bits(&mut bits, b as u32, 8);
    }
    let cap_bits = spec.data_codewords * 8;
    let term = (cap_bits - bits.len()).min(4);
    push_bits(&mut bits, 0, term);
    while bits.len() % 8 != 0 {
        bits.push(false);
    }
    let mut data_cw = Vec::with_capacity(spec.data_codewords);
    for chunk in bits.chunks(8) {
        let mut byte = 0u8;
        for &bit in chunk {
            byte = (byte << 1) | (bit as u8);
        }
        data_cw.push(byte);
    }
    let pad_cycle = [0xECu8, 0x11u8];
    let mut pad_i = 0;
    while data_cw.len() < spec.data_codewords {
        data_cw.push(pad_cycle[pad_i & 1]);
        pad_i += 1;
    }

    // 2. Split into blocks & compute Reed-Solomon EC codewords
    let base_len = spec.data_codewords / spec.num_blocks;
    let extra = spec.data_codewords % spec.num_blocks;
    let short_blocks = spec.num_blocks - extra;
    let mut data_blocks: Vec<Vec<u8>> = Vec::with_capacity(spec.num_blocks);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(spec.num_blocks);
    let generator = rs_generator(spec.ec_per_block);
    let mut cursor = 0;
    for b in 0..spec.num_blocks {
        let blen = base_len + if b >= short_blocks { 1 } else { 0 };
        let blk = data_cw[cursor..cursor + blen].to_vec();
        cursor += blen;
        ec_blocks.push(rs_remainder(&blk, &generator));
        data_blocks.push(blk);
    }

    // Interleave data and EC codewords
    let max_d = base_len + usize::from(extra > 0);
    let mut all_cw = Vec::with_capacity(spec.data_codewords + spec.num_blocks * spec.ec_per_block);
    for i in 0..max_d {
        for blk in &data_blocks {
            if i < blk.len() {
                all_cw.push(blk[i]);
            }
        }
    }
    for i in 0..spec.ec_per_block {
        for ec in &ec_blocks {
            all_cw.push(ec[i]);
        }
    }

    // 3. Allocate matrix & place function patterns
    let size = spec.version * 4 + 17;
    let mut modules = vec![false; size * size];
    let mut is_fn = vec![false; size * size];

    draw_finder(&mut modules, &mut is_fn, size, 0, 0);
    draw_finder(&mut modules, &mut is_fn, size, size - 7, 0);
    draw_finder(&mut modules, &mut is_fn, size, 0, size - 7);

    // Timing patterns
    for i in 8..(size - 8) {
        let dark = (i % 2) == 0;
        set_fn(&mut modules, &mut is_fn, size, i, 6, dark);
        set_fn(&mut modules, &mut is_fn, size, 6, i, dark);
    }

    // Alignment patterns
    for &ay in spec.alignments {
        for &ax in spec.alignments {
            let in_tl = ax <= 8 && ay <= 8;
            let in_tr = ax >= size - 9 && ay <= 8;
            let in_bl = ax <= 8 && ay >= size - 9;
            if !in_tl && !in_tr && !in_bl {
                draw_alignment(&mut modules, &mut is_fn, size, ax, ay);
            }
        }
    }

    // Reserve format info + dark module
    draw_format_bits(&mut modules, &mut is_fn, size, 0); // placeholder to reserve
    if spec.version >= 7 {
        draw_version_bits(&mut modules, &mut is_fn, size, spec.version);
    }

    // 4. Place data bits in zig-zag order + apply Mask 0 ((x + y) % 2 == 0)
    let mut bit_idx = 0usize;
    let total_bits = all_cw.len() * 8;
    let mut right = (size as isize) - 1;
    let mut upward = true;
    while right >= 1 {
        if right == 6 {
            right -= 1;
        }
        for step in 0..size {
            let y = if upward { size - 1 - step } else { step };
            for dx in 0..2 {
                let x = (right - dx) as usize;
                let idx = y * size + x;
                if !is_fn[idx] {
                    let bit = if bit_idx < total_bits {
                        ((all_cw[bit_idx >> 3] >> (7 - (bit_idx & 7))) & 1) != 0
                    } else {
                        false
                    };
                    bit_idx += 1;
                    let mask = ((x + y) & 1) == 0;
                    modules[idx] = bit ^ mask;
                }
            }
        }
        upward = !upward;
        right -= 2;
    }

    // 5. Write final format info for ECC-L (01) + Mask 0 (000) -> data = 01000
    draw_format_bits(&mut modules, &mut is_fn, size, 0b01_000);

    Some(QrMatrix { size, modules })
}

fn push_bits(out: &mut Vec<bool>, val: u32, count: usize) {
    for i in (0..count).rev() {
        out.push(((val >> i) & 1) != 0);
    }
}

fn set_fn(modules: &mut [bool], is_fn: &mut [bool], size: usize, x: usize, y: usize, dark: bool) {
    let idx = y * size + x;
    modules[idx] = dark;
    is_fn[idx] = true;
}

fn draw_finder(modules: &mut [bool], is_fn: &mut [bool], size: usize, ox: usize, oy: usize) {
    for dy in -1isize..=7 {
        for dx in -1isize..=7 {
            let xx = ox as isize + dx;
            let yy = oy as isize + dy;
            if xx < 0 || yy < 0 || xx >= size as isize || yy >= size as isize {
                continue;
            }
            let dark = if dx < 0 || dy < 0 || dx > 6 || dy > 6 {
                false
            } else {
                dx == 0 || dx == 6 || dy == 0 || dy == 6 || (2..=4).contains(&dx) && (2..=4).contains(&dy)
            };
            set_fn(modules, is_fn, size, xx as usize, yy as usize, dark);
        }
    }
}

fn draw_alignment(modules: &mut [bool], is_fn: &mut [bool], size: usize, cx: usize, cy: usize) {
    for dy in -2isize..=2 {
        for dx in -2isize..=2 {
            let d = dx.abs().max(dy.abs());
            let dark = d != 1;
            set_fn(
                modules,
                is_fn,
                size,
                (cx as isize + dx) as usize,
                (cy as isize + dy) as usize,
                dark,
            );
        }
    }
}

fn draw_format_bits(modules: &mut [bool], is_fn: &mut [bool], size: usize, data5: u32) {
    let mut rem = data5 << 10;
    for i in (0..5).rev() {
        if (rem >> (i + 10)) & 1 != 0 {
            rem ^= 0b10100110111 << i;
        }
    }
    let bits = ((data5 << 10) | rem) ^ 0b101010000010010;
    // Around top-left finder
    for i in 0..=5 {
        set_fn(modules, is_fn, size, 8, i, ((bits >> i) & 1) != 0);
    }
    set_fn(modules, is_fn, size, 8, 7, ((bits >> 6) & 1) != 0);
    set_fn(modules, is_fn, size, 8, 8, ((bits >> 7) & 1) != 0);
    set_fn(modules, is_fn, size, 7, 8, ((bits >> 8) & 1) != 0);
    for i in 9..15 {
        set_fn(modules, is_fn, size, 14 - i, 8, ((bits >> i) & 1) != 0);
    }
    // Bottom-left & top-right copies + dark module
    for i in 0..8 {
        set_fn(modules, is_fn, size, size - 1 - i, 8, ((bits >> i) & 1) != 0);
    }
    for i in 8..15 {
        set_fn(modules, is_fn, size, 8, size - 15 + i, ((bits >> i) & 1) != 0);
    }
    set_fn(modules, is_fn, size, 8, size - 8, true);
}

fn draw_version_bits(modules: &mut [bool], is_fn: &mut [bool], size: usize, version: usize) {
    let v = version as u32;
    let mut rem = v << 12;
    for i in (0..6).rev() {
        if (rem >> (i + 12)) & 1 != 0 {
            rem ^= 0x1F25 << i;
        }
    }
    let bits = (v << 12) | rem;
    for i in 0..18 {
        let dark = ((bits >> i) & 1) != 0;
        let a = size - 11 + (i % 3);
        let b = i / 3;
        set_fn(modules, is_fn, size, a, b, dark);
        set_fn(modules, is_fn, size, b, a, dark);
    }
}

fn gf_mul(mut x: u8, mut y: u8) -> u8 {
    let mut z = 0u8;
    for _ in 0..8 {
        if (y & 1) != 0 {
            z ^= x;
        }
        let hi = (x & 0x80) != 0;
        x <<= 1;
        if hi {
            x ^= 0x1D;
        }
        y >>= 1;
    }
    z
}

fn rs_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            poly[j] = gf_mul(poly[j], root);
            if j + 1 < degree {
                poly[j] ^= poly[j + 1];
            }
        }
        root = gf_mul(root, 2);
    }
    poly
}

fn rs_remainder(data: &[u8], generator: &[u8]) -> Vec<u8> {
    let mut rem = vec![0u8; generator.len()];
    for &b in data {
        let factor = b ^ rem[0];
        rem.rotate_left(1);
        *rem.last_mut().unwrap() = 0;
        for (r, &g) in rem.iter_mut().zip(generator.iter()) {
            *r ^= gf_mul(g, factor);
        }
    }
    rem
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_login_url_with_valid_finder_patterns() {
        let qr = encode_qr("https://music.163.com/login?codekey=abcdef123456").unwrap();
        assert!(qr.size >= 29);
        assert!(qr.is_dark(0, 0));
        assert!(qr.is_dark(3, 3));
        assert!(!qr.is_dark(1, 1));
    }
}
