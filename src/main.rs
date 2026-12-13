#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod dsp;
mod state;
mod tray;
mod ui;

fn main() {
    let (icon_rgba, icon_w, icon_h) = tray::app_icon_rgba();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([1100.0, 760.0])
            .with_title("MICGOVORIK")
            .with_icon(egui::IconData { rgba: icon_rgba.into(), width: icon_w, height: icon_h })
            .with_decorations(false)
            .with_transparent(true),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let result = eframe::run_native(
        "MICGOVORIK",
        options,
        Box::new(|cc| {
            let mut style = egui::Style::default();
            style.visuals = egui::Visuals::dark();
            style.visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(56, 189, 248, 200);
            style.visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(248, 250, 252, 220));
            style.visuals.hyperlink_color = egui::Color32::from_rgb(56, 189, 248);
            style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(30, 34, 48);
            style.visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(17, 19, 26);
            style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 34, 48));
            style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(203, 213, 225));
            style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(30, 34, 48);
            style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 189, 248));
            style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(248, 250, 252));
            style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(56, 189, 248);
            style.visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 189, 248));
            style.visuals.widgets.open.bg_fill = egui::Color32::from_rgb(17, 19, 26);
            style.visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 189, 248));
            style.visuals.window_fill = egui::Color32::from_rgb(17, 19, 26);
            style.visuals.panel_fill = egui::Color32::from_rgba_unmultiplied(0, 0, 0, 0);
            style.visuals.override_text_color = Some(egui::Color32::from_rgb(226, 232, 240));
            style.spacing.slider_width = 220.0;
            style.spacing.item_spacing = egui::vec2(8.0, 4.0);
            style.spacing.button_padding = egui::vec2(10.0, 4.0);
            cc.egui_ctx.options_mut(|o| o.warn_on_id_clash = false);
            cc.egui_ctx.set_style_of(egui::Theme::Dark, style);
            Ok(Box::new(ui::VoiceApp::new(cc)))
        }),
    );
    if let Err(e) = result {
        eprintln!("Запуск приложения не удался: {e:?}");
    }
}
