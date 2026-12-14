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
        let mut save_req: Option<(String, String)> = None;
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
        if !self.myinst_status.is_empty() {
            let status = self.myinst_status.clone();
            body.add_sized(
                egui::vec2(body.available_width(), 18.0),
                egui::Label::new(status).wrap_mode(egui::TextWrapMode::Truncate),
            );
        }
        body.separator();
        let remaining_height = body.available_height().max(0.0);
        let total_rows = self.myinst_results.len();
        let scroll_out = egui::ScrollArea::vertical()
            .id_salt("myinstants_results")
            .auto_shrink([false, false])
            .max_height(remaining_height)
            .show_rows(&mut body, 34.0, total_rows, |ui, visible_rows| {
                for idx in visible_rows {
                    let Some((name, url)) = self.myinst_results.get(idx) else {
                        continue;
                    };
                    let width = ui.available_width();
                    let (row, _row_resp) = ui.allocate_exact_size(egui::vec2(width, 34.0), egui::Sense::hover());
                    let gap = 4.0;
                    let play_width = 34.0;
                    let add_width = 68.0;
                    let add_rect = egui::Rect::from_min_size(
                        egui::pos2(row.right() - add_width, row.top()),
                        egui::vec2(add_width, row.height()),
                    );
                    let play_rect = egui::Rect::from_min_size(
                        egui::pos2(add_rect.left() - gap - play_width, row.top()),
                        egui::vec2(play_width, row.height()),
                    );
                    let title_rect = egui::Rect::from_min_size(
                        egui::pos2(row.left(), row.top()),
                        egui::vec2((play_rect.left() - gap - row.left()).max(0.0), row.height()),
                    );
                    clipped_cell(ui, title_rect, ("search_title", idx), |child| {
                        let mut clean = name.replace(['\r', '\n'], " ");
                        if let Some(secs) = self.myinst_durations.get(url.as_str()) {
                            clean = format!("{} · {}", clean, fmt_pad_duration(*secs));
                        }
                        let resp = child.add_sized(
                            title_rect.size(),
                            egui::Label::new(clean).wrap_mode(egui::TextWrapMode::Truncate),
                        );
                        resp.on_hover_text(name.clone());
                    });
                    let playing = self.myinst_preview_url.as_deref() == Some(url.as_str())
                        && self.myinst_preview_until.map(|tt| tt > Instant::now()).unwrap_or(false);
                    let play_clicked = clipped_cell(ui, play_rect, ("search_play", idx), |child| {
                        let (prect, presp) = child.allocate_exact_size(play_rect.size(), egui::Sense::click());
                        let pp = child.painter();
                        pp.rect_filled(prect, 8.0, if presp.hovered() { rgba(255, 255, 255, 26) } else { rgba(255, 255, 255, 13) });
                        pp.rect_stroke(prect, 8.0, egui::Stroke::new(1.0, rgba(255, 255, 255, 30)), egui::StrokeKind::Inside);
                        if playing {
                            pp.rect_filled(egui::Rect::from_center_size(prect.center(), egui::vec2(9.0, 9.0)), 1.5, C_WHITE);
                        } else {
                            let c = prect.center();
                            pp.add(egui::Shape::convex_polygon(
                                vec![egui::pos2(c.x - 4.0, c.y - 6.0), egui::pos2(c.x - 4.0, c.y + 6.0), egui::pos2(c.x + 6.0, c.y)],
                                C_WHITE,
                                egui::Stroke::NONE,
                            ));
                        }
                        presp.clone().on_hover_text("Предпрослушка без сохранения на диск");
                        presp.clicked()
                    });
                    let add_clicked = clipped_cell(ui, add_rect, ("search_add", idx), |child| {
                        glass_btn(child, "+ Пэд", add_rect.size(), 1, true)
                            .on_hover_text("Скачать в папку sounds и загрузить в свободный пэд")
                            .clicked()
                    });
                    if play_clicked {
                        preview_req = Some(url.clone());
                    } else if add_clicked {
                        save_req = Some((name.clone(), url.clone()));
                    }
                }
            });
        {
            let offset_y = scroll_out.state.clamped_offset().y;
            let remaining = (total_rows as f32) * 34.0 - (offset_y + remaining_height);
            if remaining < 120.0 && total_rows > 0 && !self.myinst_loading && !self.myinst_loading_more && !self.myinst_end {
                self.launch_myinst_next_page();
            }
        }
        if self.myinst_loading_more {
            let (lrect, _lr) = body.allocate_exact_size(egui::vec2(body.available_width(), 18.0), egui::Sense::hover());
            body.painter().with_clip_rect(lrect).text(lrect.left_center(), egui::Align2::LEFT_CENTER, "Загрузка следующей страницы…", egui::FontId::proportional(11.0), C_MUTED);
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
        self.myinst_status = String::from("Загрузка с MyInstants…");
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
        let (tx, rx) = std::sync::mpsc::channel();
        self.myinst_rx = Some(rx);
        self.myinst_status = String::from("Загрузка превью…");
        self.myinst_preview_url = Some(url.clone());
        self.myinst_preview_until = None;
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
        self.myinst_status = format!("Скачивание «{name}»…");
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

    pub(super) fn poll_myinst(&mut self) {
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
                    self.myinst_status = format!("Найдено: {}", self.myinst_results.len());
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
                    self.myinst_status = format!("Найдено: {}", self.myinst_results.len());
                }
                MyinstMsg::PreviewReady(purl, samples) => {
                    let secs = samples.len() as f32 / 48000.0;
                    self.myinst_durations.insert(purl.clone(), secs);
                    self.myinst_preview_url = Some(purl);
                    self.soundpad.preview(samples);
                    self.myinst_status = String::from("Предпрослушка…");
                    self.myinst_preview_until = Some(Instant::now() + Duration::from_secs_f32(secs));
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
                        Some(p) => match self.soundpad.import_file(p, path.clone()) {
                            Ok(()) => {
                                self.myinst_status = format!("Сохранено в пэд {}", p + 1);
                                self.select_sp_pad(p);
                            }
                            Err(e) => {
                                self.myinst_status = e;
                            }
                        },
                        None => {
                            self.myinst_status = String::from("Нет свободных пэдов — очистите один из пэдов");
                        }
                    }
                }
                MyinstMsg::Failed(e) => {
                    self.myinst_loading = false;
                    self.myinst_loading_more = false;
                    self.myinst_preview_until = None;
                    self.myinst_status = e;
                }
            }
        }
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
