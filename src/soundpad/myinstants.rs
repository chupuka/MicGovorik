use std::time::Duration;

pub fn myinst_url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn myinst_fetch(url: &str) -> Result<String, String> {
    ureq::get(url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MicGovorik")
        .set("Accept-Language", "en-US,en;q=0.8")
        .timeout(Duration::from_secs(15))
        .call()
        .map_err(|e| format!("Ошибка сети: {e}"))?
        .into_string()
        .map_err(|e| format!("Ошибка чтения ответа: {e}"))
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">")
}

pub fn parse_myinstants(html: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = html[pos..].find("play('/media/sounds/") {
        let start = pos + rel + "play('/media/sounds/".len();
        let Some(end_rel) = html[start..].find('\u{27}') else {
            break;
        };
        let path = &html[start..start + end_rel];
        pos = start + end_rel + 1;
        if !path.ends_with(".mp3") {
            continue;
        }
        let url = format!("https://myinstants.com/media/sounds/{path}");
        let mut name = String::new();
        if let Some(li_rel) = html[pos..].find("instant-link") {
            let li = pos + li_rel;
            if let Some(gt_rel) = html[li..].find('>') {
                let text_start = li + gt_rel + 1;
                if let Some(lt) = html[text_start..].find('<') {
                    name = html[text_start..text_start + lt].trim().to_string();
                }
            }
        }
        if name.is_empty() {
            name = path.trim_end_matches(".mp3").replace('-', " ");
        }
        let name = decode_html_entities(&name);
        if !out.iter().any(|(_, u)| u == &url) {
            out.push((name, url));
        }
        if out.len() >= 30 {
            break;
        }
    }
    if out.is_empty() {
        let mut pos2 = 0usize;
        while let Some(rel) = html[pos2..].find("data-url=\"") {
            let start = pos2 + rel + "data-url=\"".len();
            let Some(end_rel) = html[start..].find('"') else {
                break;
            };
            let url = &html[start..start + end_rel];
            pos2 = start + end_rel + 1;
            if !url.contains(".mp3") {
                continue;
            }
            let mut name = String::new();
            if let Some(bi) = html[..start].rfind("instant-link__title\">") {
                let ns = bi + "instant-link__title\">".len();
                if let Some(ne) = html[ns..].find('<') {
                    name = html[ns..ns + ne].trim().to_string();
                }
            }
            if name.is_empty() {
                name = url.rsplit('/').next().unwrap_or("sound").trim_end_matches(".mp3").to_string();
            }
            let name = decode_html_entities(&name);
            if !out.iter().any(|(_, u)| u == url) {
                out.push((name, url.to_string()));
            }
            if out.len() >= 30 {
                break;
            }
        }
    }
    out
}

pub fn myinst_download(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let resp = ureq::get(url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MicGovorik")
        .timeout(Duration::from_secs(20))
        .call()
        .map_err(|e| format!("Ошибка сети: {e}"))?;
    let mut bytes: Vec<u8> = Vec::new();
    resp.into_reader().take((limit + 1) as u64).read_to_end(&mut bytes).map_err(|e| format!("Ошибка загрузки: {e}"))?;
    if bytes.len() > limit {
        return Err(String::from("Файл слишком большой"));
    }
    Ok(bytes)
}


fn parse_content_range_total(value: &str) -> Option<u64> {
    let total = value.rsplit('/').next()?.trim();
    if total == "*" {
        return None;
    }
    total.parse::<u64>().ok()
}

fn mp3_frame_info(bytes: &[u8], off: usize) -> Option<(u32, u32, usize, usize, bool)> {
    if off + 4 > bytes.len() {
        return None;
    }
    let b0 = bytes[off];
    let b1 = bytes[off + 1];
    let b2 = bytes[off + 2];
    let b3 = bytes[off + 3];
    if b0 != 0xFF || (b1 & 0xE0) != 0xE0 {
        return None;
    }
    let version = (b1 >> 3) & 3;
    let layer = (b1 >> 1) & 3;
    if version == 1 || layer != 1 {
        return None;
    }
    let br_idx = ((b2 >> 4) & 0x0F) as usize;
    let sr_idx = ((b2 >> 2) & 3) as usize;
    if br_idx == 0 || br_idx == 15 || sr_idx == 3 {
        return None;
    }
    let bitrate = match version {
        3 => [0u32, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0][br_idx] * 1000,
        _ => [0u32, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160, 0][br_idx] * 1000,
    };
    let sample_rate = match version {
        3 => [44100u32, 48000, 32000][sr_idx],
        2 => [22050u32, 24000, 16000][sr_idx],
        _ => [11025u32, 12000, 8000][sr_idx],
    };
    let padding = ((b2 >> 1) & 1) as usize;
    let mpeg1 = version == 3;
    let frame_size = if mpeg1 {
        (144 * bitrate as usize / sample_rate as usize) + padding
    } else {
        (72 * bitrate as usize / sample_rate as usize) + padding
    };
    if frame_size < 4 {
        return None;
    }
    let mono = ((b3 >> 6) & 3) == 3;
    let side_info = if mpeg1 {
        if mono { 17 } else { 32 }
    } else if mono {
        9
    } else {
        17
    };
    Some((bitrate, sample_rate, frame_size, side_info, mpeg1))
}

fn find_mp3_frame(bytes: &[u8]) -> Option<(usize, u32, u32, usize, usize, bool)> {
    let start = if bytes.len() >= 10 && &bytes[0..3] == b"ID3" {
        let size = (((bytes[6] & 0x7F) as usize) << 21)
            | (((bytes[7] & 0x7F) as usize) << 14)
            | (((bytes[8] & 0x7F) as usize) << 7)
            | ((bytes[9] & 0x7F) as usize);
        (10 + size).min(bytes.len())
    } else {
        0
    };
    let mut i = start;
    while i + 4 <= bytes.len() {
        if bytes[i] == 0xFF {
            if let Some((bitrate, sample_rate, frame_size, side_info, mpeg1)) = mp3_frame_info(bytes, i) {
                let next_ok = if i + frame_size + 4 <= bytes.len() {
                    mp3_frame_info(bytes, i + frame_size).is_some()
                } else {
                    bytes.len() - i >= 16
                };
                if next_ok {
                    return Some((i, bitrate, sample_rate, frame_size, side_info, mpeg1));
                }
            }
        }
        i += 1;
    }
    None
}

pub fn parse_mp3_duration(head: &[u8], total_size: Option<u64>) -> Option<f32> {
    let (off, bitrate, sample_rate, _frame_size, side_info, mpeg1) = find_mp3_frame(head)?;
    let xing_off = off + 4 + side_info;
    if xing_off + 12 <= head.len() {
        let tag = &head[xing_off..xing_off + 4];
        if tag == b"Xing" || tag == b"Info" {
            let flags = u32::from_be_bytes([head[xing_off + 4], head[xing_off + 5], head[xing_off + 6], head[xing_off + 7]]);
            if flags & 1 != 0 {
                let frames = u32::from_be_bytes([head[xing_off + 8], head[xing_off + 9], head[xing_off + 10], head[xing_off + 11]]);
                if frames > 0 {
                    let spf = if mpeg1 { 1152.0f32 } else { 576.0f32 };
                    let secs = frames as f32 * spf / sample_rate as f32;
                    if secs.is_finite() && secs > 0.0 && secs < 36000.0 {
                        return Some(secs);
                    }
                }
            }
        }
    }
    let total = total_size?;
    let secs = (total as f64 * 8.0) / bitrate as f64;
    if secs.is_finite() && secs > 0.0 && secs < 36000.0 {
        Some(secs as f32)
    } else {
        None
    }
}

pub fn myinst_probe_duration(url: &str) -> Option<f32> {
    use std::io::Read;
    let resp = ureq::get(url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MicGovorik")
        .set("Range", "bytes=0-16383")
        .timeout(Duration::from_secs(12))
        .call()
        .ok()?;
    let status = resp.status();
    let content_range = resp.header("Content-Range").map(|s| s.to_string());
    let content_length = resp.header("Content-Length").and_then(|s| s.parse::<u64>().ok());
    let mut head: Vec<u8> = Vec::new();
    resp.into_reader().take(16384).read_to_end(&mut head).ok()?;
    let total_size = content_range
        .as_deref()
        .and_then(parse_content_range_total)
        .or_else(|| if status == 200 { content_length } else { None });
    parse_mp3_duration(&head, total_size)
}

#[cfg(test)]
mod duration_tests {
    use super::*;

    fn mp3_head_with_xing(frames: u32) -> Vec<u8> {
        let mut head = vec![0u8; 900];
        head[0] = 0xFF;
        head[1] = 0xFB;
        head[2] = 0x90;
        head[3] = 0x00;
        head[417] = 0xFF;
        head[418] = 0xFB;
        head[419] = 0x90;
        head[420] = 0x00;
        let xo = 4 + 32;
        head[xo..xo + 4].copy_from_slice(b"Xing");
        head[xo + 4..xo + 8].copy_from_slice(&1u32.to_be_bytes());
        head[xo + 8..xo + 12].copy_from_slice(&frames.to_be_bytes());
        head
    }

    #[test]
    fn content_range_total_parses() {
        assert_eq!(parse_content_range_total("bytes 0-16383/123456"), Some(123456));
        assert_eq!(parse_content_range_total("bytes 0-100/*"), None);
    }

    #[test]
    fn xing_header_duration_is_used() {
        let head = mp3_head_with_xing(100);
        let secs = parse_mp3_duration(&head, Some(1_000_000)).unwrap();
        let expected = 100.0 * 1152.0 / 44100.0;
        assert!((secs - expected).abs() < 0.001);
    }

    #[test]
    fn bitrate_fallback_uses_total_size() {
        let mut head = vec![0u8; 900];
        head[0] = 0xFF;
        head[1] = 0xFB;
        head[2] = 0x90;
        head[3] = 0x00;
        head[417] = 0xFF;
        head[418] = 0xFB;
        head[419] = 0x90;
        head[420] = 0x00;
        let secs = parse_mp3_duration(&head, Some(160_000)).unwrap();
        assert!((secs - 10.0).abs() < 0.001);
    }
}
