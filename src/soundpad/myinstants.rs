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

