#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod soundpad;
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
            style.visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(139, 124, 246, 215);
            style.visuals.selection.stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(240, 244, 252));
            style.visuals.hyperlink_color = egui::Color32::from_rgb(167, 155, 250);
            style.visuals.warn_fg_color = egui::Color32::from_rgb(232, 185, 90);
            style.visuals.error_fg_color = egui::Color32::from_rgb(229, 83, 75);
            style.visuals.extreme_bg_color = egui::Color32::from_rgb(11, 14, 23);
            style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(26, 32, 50);
            style.visuals.widgets.inactive.weak_bg_fill = egui::Color32::from_rgb(18, 22, 42);
            style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(42, 51, 80));
            style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(199, 208, 224));
            style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(34, 43, 70);
            style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(139, 124, 246));
            style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(240, 244, 252));
            style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(139, 124, 246);
            style.visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(20, 18, 44));
            style.visuals.widgets.open.bg_fill = egui::Color32::from_rgb(20, 24, 41);
            style.visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0, egui::Color32::from_rgb(42, 51, 80));
            style.visuals.window_fill = egui::Color32::from_rgb(16, 18, 29);
            style.visuals.panel_fill = egui::Color32::from_rgb(16, 18, 29);
            style.visuals.override_text_color = Some(egui::Color32::from_rgb(232, 237, 247));
            style.spacing.slider_width = 200.0;
            style.spacing.item_spacing = egui::vec2(8.0, 5.0);
            style.spacing.button_padding = egui::vec2(10.0, 5.0);
            cc.egui_ctx.options_mut(|o| o.warn_on_id_clash = false);
            cc.egui_ctx.set_style_of(egui::Theme::Dark, style);
            Ok(Box::new(ui::VoiceApp::new(cc)))
        }),
    );
    if let Err(e) = result {
        eprintln!("Запуск приложения не удался: {e:?}");
    }
}
