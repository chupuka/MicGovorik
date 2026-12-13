fn inside_round_rect(u: f32, v: f32) -> bool {
    let m = 0.015f32;
    let r = 0.21f32;
    if u < m || u > 1.0 - m || v < m || v > 1.0 - m {
        return false;
    }
    let cx = u.clamp(m + r, 1.0 - m - r);
    let cy = v.clamp(m + r, 1.0 - m - r);
    let dx = u - cx;
    let dy = v - cy;
    dx * dx + dy * dy <= r * r
}

fn inside_glyph(u: f32, v: f32) -> bool {
    let dx = u - 0.5;
    let seg_y = v.clamp(0.27, 0.44);
    let dy = v - seg_y;
    let capsule = dx * dx + dy * dy <= 0.0121;
    let ring_d = (dx * dx + (v - 0.36) * (v - 0.36)).sqrt();
    let cradle = v >= 0.36 && ring_d >= 0.235 && ring_d <= 0.295;
    let stem = dx.abs() <= 0.028 && v >= 0.58 && v <= 0.80;
    let base = dx.abs() <= 0.17 && v >= 0.775 && v <= 0.825;
    capsule || cradle || stem || base
}

fn rasterize(size: usize) -> Vec<u8> {
    let subs = if size >= 128 { 3usize } else { 4usize };
    let mut data = vec![0u8; size * size * 4];
    let bg = (13.0f32, 16.0f32, 26.0f32);
    let c_top = (56.0f32, 189.0f32, 248.0f32);
    let c_bot = (129.0f32, 140.0f32, 248.0f32);
    let total = (subs * subs) as f32;
    for y in 0..size {
        for x in 0..size {
            let mut bg_hit = 0.0f32;
            let mut fg_hit = 0.0f32;
            for sy in 0..subs {
                for sx in 0..subs {
                    let u = (x as f32 + (sx as f32 + 0.5) / subs as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / subs as f32) / size as f32;
                    if inside_round_rect(u, v) {
                        bg_hit += 1.0;
                    }
                    if inside_glyph(u, v) {
                        fg_hit += 1.0;
                    }
                }
            }
            let bg_c = bg_hit / total;
            if bg_c <= 0.0 {
                continue;
            }
            let fg_c = (fg_hit / total).min(bg_c);
            let rest = (bg_c - fg_c).max(0.0);
            let v = (y as f32 + 0.5) / size as f32;
            let fg = (c_top.0 + (c_bot.0 - c_top.0) * v, c_top.1 + (c_bot.1 - c_top.1) * v, c_top.2 + (c_bot.2 - c_top.2) * v);
            let idx = (y * size + x) * 4;
            data[idx] = ((fg.0 * fg_c + bg.0 * rest) / bg_c) as u8;
            data[idx + 1] = ((fg.1 * fg_c + bg.1 * rest) / bg_c) as u8;
            data[idx + 2] = ((fg.2 * fg_c + bg.2 * rest) / bg_c) as u8;
            data[idx + 3] = (bg_c * 255.0) as u8;
        }
    }
    data
}

fn write_ico(path: &std::path::Path) {
    let sizes = [16usize, 32, 48, 256];
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut entries: Vec<u8> = Vec::new();
    let mut blobs: Vec<u8> = Vec::new();
    let mut offset = (6 + 16 * sizes.len()) as u32;
    for &size in &sizes {
        let rgba = rasterize(size);
        let xor_len = size * size * 4;
        let and_row = ((size + 31) / 32) * 4;
        let and_len = and_row * size;
        let mut bmp: Vec<u8> = Vec::new();
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&(size as u32).to_le_bytes());
        bmp.extend_from_slice(&((size * 2) as u32).to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&((xor_len + and_len) as u32).to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        for y in (0..size).rev() {
            for x in 0..size {
                let i = (y * size + x) * 4;
                bmp.push(rgba[i + 2]);
                bmp.push(rgba[i + 1]);
                bmp.push(rgba[i]);
                bmp.push(rgba[i + 3]);
            }
        }
        bmp.extend(std::iter::repeat_n(0u8, and_len));
        let byte_dim = if size == 256 { 0u8 } else { size as u8 };
        entries.push(byte_dim);
        entries.push(byte_dim);
        entries.push(0);
        entries.push(0);
        entries.extend_from_slice(&1u16.to_le_bytes());
        entries.extend_from_slice(&32u16.to_le_bytes());
        entries.extend_from_slice(&(bmp.len() as u32).to_le_bytes());
        entries.extend_from_slice(&offset.to_le_bytes());
        offset += bmp.len() as u32;
        blobs.extend_from_slice(&bmp);
    }
    out.extend_from_slice(&entries);
    out.extend_from_slice(&blobs);
    std::fs::write(path, out).unwrap();
}

fn main() {
    #[cfg(windows)]
    {
        let out_dir = std::env::var("OUT_DIR").unwrap();
        let path = std::path::Path::new(&out_dir).join("icon.ico");
        write_ico(&path);
        let mut res = winres::WindowsResource::new();
        res.set_icon(path.to_str().unwrap());
        if let Err(e) = res.compile() {
            panic!("winres compile failed: {e}");
        }
    }
}
