pub fn inside_round_rect(u: f32, v: f32, margin: f32, radius: f32) -> bool {
    if u < margin || u > 1.0 - margin || v < margin || v > 1.0 - margin {
        return false;
    }
    let cx = u.clamp(margin + radius, 1.0 - margin - radius);
    let cy = v.clamp(margin + radius, 1.0 - margin - radius);
    let dx = u - cx;
    let dy = v - cy;
    dx * dx + dy * dy <= radius * radius
}

fn inside_bar(u: f32, v: f32, cx: f32, half_h: f32, half_w: f32) -> bool {
    let dx = u - cx;
    if dx.abs() > half_w {
        return false;
    }
    let seg = (half_h - half_w).max(0.0);
    let dy = ((v - 0.5).abs() - seg).max(0.0);
    dx * dx + dy * dy <= half_w * half_w
}

fn palette(mode: u8) -> ([f32; 3], [f32; 3], [f32; 3]) {
    match mode {
        1 => ([113.0, 113.0, 122.0], [82.0, 82.0, 92.0], [52.0, 52.0, 60.0]),
        2 => ([245.0, 158.0, 11.0], [228.0, 228.0, 231.0], [113.0, 113.0, 122.0]),
        _ => ([229.0, 57.0, 53.0], [228.0, 228.0, 231.0], [113.0, 113.0, 122.0]),
    }
}

pub fn render_icon_rgba(size: usize, mode: u8) -> Vec<u8> {
    let subs = if size >= 128 { 3usize } else { 4usize };
    let mut data = vec![0u8; size * size * 4];
    let bg = [18.0f32, 18.0, 22.0];
    let border = [46.0f32, 46.0, 54.0];
    let (center_c, adj_c, outer_c) = palette(mode);
    let colors = [outer_c, adj_c, center_c, adj_c, outer_c];
    let half_heights = [0.105f32, 0.175, 0.255, 0.175, 0.105];
    let margin = 0.02f32;
    let radius = 0.21f32;
    let border_t = 0.018f32;
    let bar_hw = 0.047f32;
    let bar_pitch = 0.128f32;
    let total = (subs * subs) as f32;
    for y in 0..size {
        for x in 0..size {
            let mut r = 0.0f32;
            let mut g = 0.0f32;
            let mut b = 0.0f32;
            let mut hits = 0.0f32;
            for sy in 0..subs {
                for sx in 0..subs {
                    let u = (x as f32 + (sx as f32 + 0.5) / subs as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / subs as f32) / size as f32;
                    if !inside_round_rect(u, v, margin, radius) {
                        continue;
                    }
                    hits += 1.0;
                    let inner_r = (radius - border_t).max(0.02);
                    let mut col = if inside_round_rect(u, v, margin + border_t, inner_r) { bg } else { border };
                    for (i, &half_h) in half_heights.iter().enumerate() {
                        let cx = 0.5 + (i as f32 - 2.0) * bar_pitch;
                        if inside_bar(u, v, cx, half_h, bar_hw) {
                            col = colors[i];
                            break;
                        }
                    }
                    r += col[0];
                    g += col[1];
                    b += col[2];
                }
            }
            if hits > 0.0 {
                let idx = (y * size + x) * 4;
                data[idx] = (r / hits) as u8;
                data[idx + 1] = (g / hits) as u8;
                data[idx + 2] = (b / hits) as u8;
                data[idx + 3] = (hits / total * 255.0) as u8;
            }
        }
    }
    data
}
