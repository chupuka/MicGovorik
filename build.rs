include!("src/icon_gen.rs");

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
        let rgba = render_icon_rgba(size, 0);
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
    println!("cargo:rerun-if-changed=src/icon_gen.rs");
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
