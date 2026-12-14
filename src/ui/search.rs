use super::theme::*;
use super::*;
use super::pads::fmt_pad_duration;
use crate::soundpad::myinstants::{myinst_download, myinst_fetch, myinst_url_encode, parse_myinstants};

impl VoiceApp {
    pub(super) fn myinst_search_screen(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let clip = ui.clip_rect().intersect(rect);
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("myinst_search_body")
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        body.set_clip_rect(clip);
        body.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        body.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let input_w = (rect.width() - 76.0 - 34.0 - 16.0).max(120.0);
        let mut search_req = false;
        let mut close_req = false;
        let mut preview_req: Option<String> = None;
        let mut stop_preview_req = false;
        let mut save_req: Option<(String, String)> = None;
        let mut tag_query: Option<String> = None;
        body.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.myinst_query)
                    .hint_text("Запрос, например: airhorn")
                    .desired_width(input_w),
            );
            if resp.has_focus() && ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
                search_req = true;
            }
            if glass_btn(ui, "Найти", egui::vec2(76.0, 28.0), 1, true).clicked() {
                search_req = true;
            }
            if glass_btn(ui, "×", egui::vec2(34.0, 28.0), 0, true).on_hover_text("Назад к пэдам").clicked() {
                close_req = true;
            }
        });
        {
            let tags: [(&str, &str); 8] = [
                ("Тренды", ""),
                ("Vine Boom", "Vine Boom"),
                ("Airhorn", "Airhorn"),
                ("Phonk", "Phonk"),
                ("Anime", "Anime"),
                ("Discord", "Discord"),
                ("Bruh", "Bruh"),
                ("Rizz", "Rizz"),
            ];
            let counter_text = format!("Найдено: {}", self.myinst_results.len());
            let counter_w = 78.0f32;
            let row_h = 26.0f32;
            let (tags_row, _tr) = body.allocate_exact_size(egui::vec2(body.available_width(), row_h), egui::Sense::hover());
            let counter_rect = egui::Rect::from_min_size(egui::pos2(tags_row.right() - counter_w, tags_row.top()), egui::vec2(counter_w, row_h));
            body.painter().with_clip_rect(counter_rect).text(counter_rect.right_center(), egui::Align2::RIGHT_CENTER, &counter_text, egui::FontId::proportional(10.5), C_MUTED);
            let chips_area = egui::Rect::from_min_max(tags_row.min, egui::pos2(counter_rect.left() - 8.0, tags_row.bottom()));
            let mut chips_ui = body.new_child(
                egui::UiBuilder::new()
                    .id_salt("myinst_tags")
                    .max_rect(chips_area)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            chips_ui.set_clip_rect(clip.intersect(chips_area));
            let current_q = self.myinst_query.trim().to_lowercase();
            egui::ScrollArea::horizontal()
                .id_salt("myinst_tags_scroll")
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(&mut chips_ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(4.0, 0.0);
                        for (label, q) in tags {
                            let w = (label.chars().count() as f32 * 5.8 + 16.0).max(36.0);
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 22.0), egui::Sense::click());
                            let active = if q.is_empty() { current_q.is_empty() } else { current_q == q.to_lowercase() };
                            let p = ui.painter();
                            let fill = if active {
                                egui::Color32::from_rgb(58, 18, 22)
                            } else if resp.hovered() {
                                egui::Color32::from_rgb(38, 38, 46)
                            } else {
                                egui::Color32::from_rgb(26, 26, 32)
                            };
                            let stroke = if active {
                                egui::Color32::from_rgb(229, 57, 53)
                            } else if resp.hovered() {
                                rgba(255, 255, 255, 46)
                            } else {
                                rgba(255, 255, 255, 20)
                            };
                            p.rect_filled(rect, 11.0, fill);
                            p.rect_stroke(rect, 11.0, egui::Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                            p.text(rect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(10.0), if active { C_WHITE } else { C_SOFT });
                            if resp.clicked() {
                                tag_query = Some(q.to_string());
                            }
                        }
                    });
                });
        }
        body.separator();
        let remaining_height = body.available_height().max(0.0);
        let total_rows = self.myinst_results.len();
        let row_h = 48.0f32;
        let preview_url_now = self.myinst_preview_url.clone();
        let preview_until_now = self.myinst_preview_until;
        let preview_started_now = self.myinst_preview_started;
        let preview_dur_now = preview_url_now.as_ref().and_then(|u| self.myinst_durations.get(u.as_str()).copied());
        let now = Instant::now();
        if preview_until_now.map(|tt| tt > now).unwrap_or(false) {
            body.ctx().request_repaint_after(Duration::from_millis(16));
        }
        let accent_colors = [
            egui::Color32::from_rgb(229, 57, 53),
            egui::Color32::from_rgb(56, 189, 248),
            egui::Color32::from_rgb(74, 222, 128),
            egui::Color32::from_rgb(251, 191, 36),
            egui::Color32::from_rgb(167, 139, 250),
            egui::Color32::from_rgb(244, 114, 182),
        ];
        let scroll_out = egui::ScrollArea::vertical()
            .id_salt("myinstants_results")
            .auto_shrink([false, false])
            .max_height(remaining_height)
            .show_rows(&mut body, row_h, total_rows, |ui, visible_rows| {
                for idx in visible_rows {
                    let Some((name, url)) = self.myinst_results.get(idx) else {
                        continue;
                    };
                    let width = ui.available_width();
                    let (row, _row_resp) = ui.allocate_exact_size(egui::vec2(width, row_h), egui::Sense::hover());
                    let card = row.shrink2(egui::vec2(0.0, 2.0));
                    let hovered = ui.rect_contains_pointer(card);
                    let playing = preview_url_now.as_deref() == Some(url.as_str())
                        && preview_until_now.map(|tt| tt > now).unwrap_or(false);
                    let progress = if playing {
                        let started = preview_started_now.unwrap_or(now);
                        let elapsed = now.saturating_duration_since(started).as_secs_f32();
                        let dur = preview_dur_now.filter(|d| *d > 0.001).unwrap_or_else(|| {
                            preview_until_now.map(|tt| tt.saturating_duration_since(started).as_secs_f32()).unwrap_or(1.0)
                        });
                        (elapsed / dur.max(0.001)).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let painter = ui.painter();
                    let fill = if hovered {
                        rgba(34, 34, 42, 210)
                    } else {
                        rgba(20, 20, 26, 190)
                    };
                    let stroke_col = if playing {
                        egui::Color32::from_rgb(229, 57, 53)
                    } else if hovered {
                        rgba(255, 255, 255, 64)
                    } else {
                        rgba(255, 255, 255, 20)
                    };
                    painter.rect_filled(card, 8.0, fill);
                    if playing && progress > 0.001 {
                        let prect = egui::Rect::from_min_size(card.min, egui::vec2(card.width() * progress, card.height()));
                        painter.rect_filled(prect, 8.0, rgba(229, 57, 53, 45));
                    }
                    if playing {
                        painter.rect_stroke(card.expand(1.0), 9.0, egui::Stroke::new(2.0, rgba(229, 57, 53, 36)), egui::StrokeKind::Inside);
                    }
                    painter.rect_stroke(card, 8.0, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
                    if playing && progress > 0.001 {
                        let lw = ((card.width() - 2.0) * progress).max(1.0);
                        let line = egui::Rect::from_min_size(egui::pos2(card.left() + 1.0, card.bottom() - 2.5), egui::vec2(lw, 2.0));
                        painter.rect_filled(line, 1.0, egui::Color32::from_rgb(229, 57, 53));
                    }
                    let accent = accent_colors[idx % accent_colors.len()];
                    let strip = egui::Rect::from_min_size(egui::pos2(card.left() + 7.0, card.top() + 9.0), egui::vec2(3.0, card.height() - 18.0));
                    painter.rect_filled(strip, 1.5, accent);
                    let num_rect = egui::Rect::from_min_size(egui::pos2(card.left() + 16.0, card.top()), egui::vec2(26.0, card.height()));
                    painter.with_clip_rect(num_rect).text(num_rect.left_center(), egui::Align2::LEFT_CENTER, format!("{:02}", idx + 1), egui::FontId::monospace(10.5), C_MUTED);
                    let gap = 6.0;
                    let add_w = 64.0;
                    let play_w = 32.0;
                    let dur_w = 44.0;
                    let add_rect = egui::Rect::from_min_size(egui::pos2(card.right() - 8.0 - add_w, card.center().y - 14.0), egui::vec2(add_w, 28.0));
                    let play_rect = egui::Rect::from_min_size(egui::pos2(add_rect.left() - gap - play_w, card.center().y - 14.0), egui::vec2(play_w, 28.0));
                    let dur_rect = egui::Rect::from_min_size(egui::pos2(play_rect.left() - gap - dur_w, card.center().y - 11.0), egui::vec2(dur_w, 22.0));
                    let title_rect = egui::Rect::from_min_max(egui::pos2(num_rect.right() + 6.0, card.top()), egui::pos2(dur_rect.left() - 8.0, card.bottom()));
                    let dur_text = self.myinst_durations.get(url.as_str()).map(|s| fmt_pad_duration(*s)).unwrap_or_else(|| String::from("--:--"));
                    let dp = ui.painter();
                    dp.rect_filled(dur_rect, 6.0, rgba(255, 255, 255, 8));
                    dp.rect_stroke(dur_rect, 6.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 18)), egui::StrokeKind::Inside);
                    dp.with_clip_rect(dur_rect).text(dur_rect.center(), egui::Align2::CENTER_CENTER, &dur_text, egui::FontId::monospace(10.0), C_MUTED);
                    {
                        let clean = name.replace(['\r', '\n'], " ");
                        let max_chars = ((title_rect.width() / 6.2).floor() as usize).max(3);
                        let shown = truncate_chars(&clean, max_chars);
                        ui.painter().with_clip_rect(title_rect).text(
                            egui::pos2(title_rect.left(), title_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            shown,
                            egui::FontId::proportional(12.0),
                            C_WHITE,
                        );
                        let tresp = ui.interact(title_rect, ui.scope_id().with(("search_title", idx)), egui::Sense::hover());
                        if tresp.hovered() {
                            tresp.on_hover_text(name.clone());
                        }
                    }
                    let play_clicked = clipped_cell(ui, play_rect, ("search_play", idx), |child| {
                        let (prect, presp) = child.allocate_exact_size(play_rect.size(), egui::Sense::click());
                        let pp = child.painter();
                        let (fill, stroke, icon_col) = if playing {
                            (
                                egui::Color32::from_rgb(229, 57, 53),
                                if presp.hovered() { egui::Color32::from_rgb(255, 170, 160) } else { egui::Color32::from_rgb(255, 130, 120) },
                                C_WHITE,
                            )
                        } else if presp.hovered() {
                            (rgba(255, 255, 255, 26), rgba(255, 255, 255, 50), C_WHITE)
                        } else {
                            (rgba(255, 255, 255, 13), rgba(255, 255, 255, 30), C_WHITE)
                        };
                        pp.rect_filled(prect, 7.0, fill);
                        pp.rect_stroke(prect, 7.0, egui::Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                        if playing {
                            let srect = egui::Rect::from_center_size(prect.center(), egui::vec2(8.0, 8.0));
                            pp.rect_filled(srect, 1.5, icon_col);
                        } else {
                            let c = prect.center();
                            pp.add(egui::Shape::convex_polygon(
                                vec![egui::pos2(c.x - 4.0, c.y - 5.5), egui::pos2(c.x - 4.0, c.y + 5.5), egui::pos2(c.x + 5.5, c.y)],
                                icon_col,
                                egui::Stroke::NONE,
                            ));
                        }
                        let tip = if playing { "Остановить предпрослушку" } else { "Предпрослушка без сохранения на диск" };
                        presp.clone().on_hover_text(tip);
                        presp.clicked()
                    });
                    let add_clicked = clipped_cell(ui, add_rect, ("search_add", idx), |child| {
                        glass_btn(child, "+ Пэд", add_rect.size(), 1, true)
                            .on_hover_text("Скачать в папку sounds и загрузить в свободный пэд")
                            .clicked()
                    });
                    if play_clicked {
                        if playing {
                            stop_preview_req = true;
                        } else {
                            preview_req = Some(url.clone());
                        }
                    } else if add_clicked {
                        save_req = Some((name.clone(), url.clone()));
                    }
                }
            });
        {
            let offset_y = scroll_out.state.clamped_offset().y;
            let remaining = (total_rows as f32) * row_h - (offset_y + remaining_height);
            if remaining < 140.0 && total_rows > 0 && !self.myinst_loading && !self.myinst_loading_more && !self.myinst_end {
                self.launch_myinst_next_page();
            }
        }
        if self.myinst_loading_more {
            let (lrect, _lr) = body.allocate_exact_size(egui::vec2(body.available_width(), 18.0), egui::Sense::hover());
            body.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Загрузка следующей страницы…", egui::FontId::proportional(11.0), C_MUTED);
        }
        if let Some(q) = tag_query {
            self.myinst_query = q;
            search_req = true;
        }
        if stop_preview_req {
            self.soundpad.stop_preview();
            self.myinst_preview_url = None;
            self.myinst_preview_until = None;
            self.myinst_preview_started = None;
        }
        if search_req {
            self.launch_myinst_search();
        }
        if let Some(url) = preview_req {
            self.launch_myinst_preview(url);
        }
        if let Some((name, url)) = save_req {
            self.launch_myinst_save(url, name);
        }
        if close_req {
            self.myinst_open = false;
        }
    }

    pub(super) fn launch_myinst_search(&mut self) {
        if self.myinst_loading {
            return;
        }
        if self.myinst_preview_url.is_some() || self.myinst_preview_until.is_some() {
            self.soundpad.stop_preview();
            self.myinst_preview_url = None;
            self.myinst_preview_until = None;
            self.myinst_preview_started = None;
        }
        let q = self.myinst_query.trim().to_string();
        self.myinst_active_query = q.clone();
        self.myinst_page = 1;
        self.myinst_end = false;
        self.myinst_loading_more = false;
        let url = if q.is_empty() {
            String::from("https://myinstants.com/en/index/us/?page=1")
        } else {
            format!("https://myinstants.com/en/search/?name={}&page=1", myinst_url_encode(&q))
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        self.myinst_loading = true;
        std::thread::spawn(move || {
            let msg = match myinst_fetch(&url) {
                Ok(html) => MyinstMsg::Results(parse_myinstants(&html)),
                Err(e) => MyinstMsg::Failed(e),
            };
            let _ = tx.send(msg);
        });
    }

    pub(super) fn launch_myinst_next_page(&mut self) {
        if self.myinst_loading || self.myinst_loading_more || self.myinst_end {
            return;
        }
        self.myinst_page += 1;
        let page = self.myinst_page;
        let q = self.myinst_active_query.clone();
        let url = if q.is_empty() {
            format!("https://myinstants.com/en/index/us/?page={page}")
        } else {
            format!("https://myinstants.com/en/search/?name={}&page={page}", myinst_url_encode(&q))
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        self.myinst_loading_more = true;
        std::thread::spawn(move || {
            let msg = match myinst_fetch(&url) {
                Ok(html) => MyinstMsg::ResultsMore(parse_myinstants(&html)),
                Err(e) => MyinstMsg::Failed(e),
            };
            let _ = tx.send(msg);
        });
    }

    pub(super) fn launch_myinst_preview(&mut self, url: String) {
        if self.myinst_preview_url.is_some() || self.myinst_preview_until.is_some() {
            self.soundpad.stop_preview();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        self.myinst_preview_url = Some(url.clone());
        self.myinst_preview_until = None;
        self.myinst_preview_started = None;
        std::thread::spawn(move || {
            let msg = match myinst_download(&url, 16 * 1024 * 1024) {
                Ok(bytes) => match crate::soundpad::decode_bytes(bytes, "mp3") {
                    Ok(clip) => MyinstMsg::PreviewReady(url.clone(), clip.samples),
                    Err(e) => MyinstMsg::Failed(format!("Не удалось декодировать звук: {e}")),
                },
                Err(e) => MyinstMsg::Failed(e),
            };
            let _ = tx.send(msg);
        });
    }

    pub(super) fn launch_myinst_save(&mut self, url: String, name: String) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        std::thread::spawn(move || {
            let msg = (|| -> Result<std::path::PathBuf, String> {
                let bytes = myinst_download(&url, 64 * 1024 * 1024)?;
                let dir = sounds_dir_path();
                std::fs::create_dir_all(&dir).map_err(|e| format!("Не удалось создать папку sounds: {e}"))?;
                let mut path = crate::soundpad::managed_download_path(&name, &bytes);
                let base = path.file_stem().and_then(|s| s.to_str()).unwrap_or("sound").to_string();
                let mut n = 1u32;
                while path.exists() {
                    path = dir.join(format!("{base}_{n}.mp3"));
                    n += 1;
                }
                std::fs::write(&path, &bytes).map_err(|e| format!("Не удалось сохранить файл: {e}"))?;
                Ok(path)
            })();
            let msg = match msg {
                Ok(path) => MyinstMsg::Saved(path),
                Err(e) => MyinstMsg::Failed(e),
            };
            let _ = tx.send(msg);
        });
    }

    fn pump_myinst_durations(&mut self) {
        while self.myinst_dur_active < 4 {
            let Some(url) = self.myinst_dur_queue.pop_front() else {
                break;
            };
            let tx = self.myinst_dur_tx.clone();
            self.myinst_dur_active += 1;
            std::thread::spawn(move || {
                let dur = crate::soundpad::myinstants::myinst_probe_duration(&url);
                let _ = tx.send((url, dur));
            });
        }
    }

    pub(super) fn queue_myinst_durations(&mut self) {
        for (_, url) in &self.myinst_results {
            if self.myinst_durations.contains_key(url) || self.myinst_dur_seen.contains(url) {
                continue;
            }
            self.myinst_dur_seen.insert(url.clone());
            self.myinst_dur_queue.push_back(url.clone());
        }
        self.pump_myinst_durations();
    }

    pub(super) fn poll_myinst(&mut self) {
        let mut dur_msgs: Vec<(String, Option<f32>)> = Vec::new();
        while let Ok(m) = self.myinst_dur_rx.try_recv() {
            dur_msgs.push(m);
        }
        for (url, dur) in dur_msgs {
            self.myinst_dur_active = self.myinst_dur_active.saturating_sub(1);
            if let Some(secs) = dur {
                if secs.is_finite() && secs > 0.0 && secs < 36000.0 {
                    self.myinst_durations.insert(url, secs);
                }
            }
        }
        if let Some(until) = self.myinst_preview_until {
            if until <= Instant::now() {
                self.myinst_preview_until = None;
                self.myinst_preview_url = None;
                self.myinst_preview_started = None;
            }
        }
        let mut msgs: Vec<MyinstMsg> = Vec::new();
        if let Some(rx) = &self.myinst_rx {
            while let Ok(m) = rx.try_recv() {
                msgs.push(m);
            }
        }
        for msg in msgs {
            match msg {
                MyinstMsg::Results(list) => {
                    self.myinst_results = list;
                    self.myinst_loading = false;
                    self.myinst_preview_url = None;
                    self.myinst_preview_until = None;
                    self.myinst_preview_started = None;
                }
                MyinstMsg::ResultsMore(list) => {
                    self.myinst_loading_more = false;
                    let mut seen: std::collections::HashSet<String> = self.myinst_results.iter().map(|(_, u)| u.clone()).collect();
                    let mut added = 0usize;
                    for item in list {
                        if seen.insert(item.1.clone()) {
                            self.myinst_results.push(item);
                            added += 1;
                        }
                    }
                    if added == 0 {
                        self.myinst_end = true;
                    }
                }
                MyinstMsg::PreviewReady(purl, samples) => {
                    let secs = samples.len() as f32 / 48000.0;
                    self.myinst_durations.insert(purl.clone(), secs);
                    self.myinst_preview_url = Some(purl);
                    self.soundpad.preview(samples);
                    let started = Instant::now();
                    self.myinst_preview_started = Some(started);
                    self.myinst_preview_until = Some(started + Duration::from_secs_f32(secs));
                }
                MyinstMsg::Saved(path) => {
                    let mut target: Option<usize> = None;
                    for i in 0..PAD_COUNT {
                        let s = self.soundpad.pad_snapshot(i);
                        if matches!(s.status, PadStatus::Empty) && s.path.is_none() {
                            target = Some(i);
                            break;
                        }
                    }
                    match target {
                        Some(p) => {
                            if self.soundpad.import_file(p, path.clone()).is_ok() {
                                self.select_sp_pad(p);
                            }
                        }
                        None => {}
                    }
                }
                MyinstMsg::Failed(_e) => {
                    self.myinst_loading = false;
                    self.myinst_loading_more = false;
                    self.myinst_preview_url = None;
                    self.myinst_preview_until = None;
                    self.myinst_preview_started = None;
                }
            }
        }
        self.queue_myinst_durations();
    }

    pub(super) fn capture_combo(ctx: &egui::Context) -> (Option<String>, bool) {
        ctx.input(|i| {
            let mut found: Option<String> = None;
            let mut cancel = false;
            for event in &i.events {
                if let egui::Event::Key { key, pressed, repeat, modifiers, .. } = event {
                    if *pressed && !*repeat {
                        if *key == egui::Key::Escape {
                            cancel = true;
                        } else {
                            let mut parts: Vec<String> = Vec::new();
                            if modifiers.ctrl {
                                parts.push(String::from("ctrl"));
                            }
                            if modifiers.alt {
                                parts.push(String::from("alt"));
                            }
                            if modifiers.shift {
                                parts.push(String::from("shift"));
                            }
                            if modifiers.command {
                                parts.push(String::from("super"));
                            }
                            parts.push(format!("{key:?}").to_lowercase());
                            found = Some(parts.join("+"));
                        }
                    }
                }
            }
            (found, cancel)
        })
    }

    pub(super) fn select_sp_pad(&mut self, index: usize) {
        self.sp_selected = index;
        let snap = self.soundpad.pad_snapshot(index);
        self.sp_name = snap.name;
        self.sp_icon = snap.icon;
    }


    pub(super) fn soundpad_input(&mut self, ctx: &egui::Context) {
        if self.sp_capture.is_some() {
            let captured = Self::capture_combo(ctx);
            if captured.1 {
                self.sp_capture = None;
            } else if let Some(text) = captured.0 {
                if let Some(target) = self.sp_capture.take() {
                    match self.soundpad.set_hotkey(target, Some(text)) {
                        Ok(()) => self.sp_message.clear(),
                        Err(e) => self.sp_message = e,
                    }
                }
            }
        }
        if self.preset_capture.is_some() {
            let captured = Self::capture_combo(ctx);
            if captured.1 {
                self.preset_capture = None;
            } else if let Some(text) = captured.0 {
                if let Some(name) = self.preset_capture.take() {
                    self.config.preset_hotkeys.retain(|n, t| n == &name || t != &text);
                    let canonical = crate::soundpad::normalize_hotkey(&text).unwrap_or(text);
                    self.config.preset_hotkeys.insert(name, canonical);
                    self.sync_preset_hotkeys();
                    self.touch();
                    self.preset_ctx = None;
                }
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| { let p = f.path().to_path_buf(); if p.as_os_str().is_empty() { None } else { Some(p) } }).collect::<Vec<_>>());
        let dropped: Vec<std::path::PathBuf> = dropped.into_iter().filter(|p| {
            p.extension().and_then(|e| e.to_str()).map(|e| matches!(e.to_ascii_lowercase().as_str(), "mp3" | "wav" | "ogg" | "flac")).unwrap_or(false)
        }).collect();
        if dropped.is_empty() {
            self.sp_message = String::from("Поддерживаются только файлы .mp3, .wav, .ogg и .flac");
            return;
        }
        let single = dropped.len() == 1;
        let pad_under = ctx.input(|i| i.pointer.latest_pos()).and_then(|pos| {
            self.sp_pad_rects.iter().position(|r| r.map(|rect| rect.contains(pos)).unwrap_or(false))
        });
        let selected = self.sp_selected;
        let mut free_pads: Vec<usize> = Vec::new();
        for idx in 0..PAD_COUNT {
            let snap = self.soundpad.pad_snapshot(idx);
            if matches!(snap.status, PadStatus::Empty) && snap.path.is_none() {
                free_pads.push(idx);
            }
        }
        let mut assigned_first: Option<usize> = None;
        let mut skipped = 0usize;
        for (_fi, path) in dropped.into_iter().enumerate() {
            let target = if single {
                if let Some(under) = pad_under {
                    Some(under)
                } else if let Some(free) = free_pads.first().copied() {
                    Some(free)
                } else {
                    Some(selected)
                }
            } else if let Some(free) = free_pads.first().copied() {
                Some(free)
            } else {
                None
            };
            if let Some(target) = target {
                if !single {
                    if let Some(pos) = free_pads.iter().position(|p| *p == target) {
                        free_pads.remove(pos);
                    }
                }
                if assigned_first.is_none() {
                    assigned_first = Some(target);
                }
                if let Err(e) = self.soundpad.import_file(target, path) {
                    self.sp_message = e;
                }
            } else {
                skipped += 1;
            }
        }
        if skipped > 0 {
            self.sp_message = format!("Нет свободных пэдов: пропущено файлов — {skipped}. Существующие клипы не перезаписаны.");
        }
        if let Some(target) = assigned_first {
            self.select_sp_pad(target);
        }
    }
}
