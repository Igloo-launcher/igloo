#![allow(dead_code)]
//! Black and white. Elevation by shades of grey; white marks the one primary action.

use eframe::egui::{self, Color32, CornerRadius, FontFamily, FontId, Margin, Stroke, TextStyle};

pub const BG: Color32 = Color32::from_rgb(18, 18, 20);
pub const PANEL: Color32 = Color32::from_rgb(24, 24, 27);
pub const RAISED: Color32 = Color32::from_rgb(36, 36, 40);
pub const HOVER: Color32 = Color32::from_rgb(46, 46, 51);
pub const LINE: Color32 = Color32::from_rgb(54, 54, 60);
pub const CARD: Color32 = Color32::from_rgb(28, 28, 31);
pub const CARD_LINE: Color32 = Color32::from_rgb(44, 44, 49);
pub const WELL: Color32 = Color32::from_rgb(13, 13, 15);
pub const TEXT: Color32 = Color32::from_rgb(192, 192, 197);
pub const HEAD: Color32 = Color32::from_rgb(226, 226, 230);
pub const MUTED: Color32 = Color32::from_rgb(138, 138, 145);
pub const FAINT: Color32 = Color32::from_rgb(102, 102, 109);
pub const WHITE: Color32 = Color32::from_rgb(230, 230, 233);
pub const BLACK: Color32 = Color32::from_rgb(18, 18, 20);

pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

pub fn bold(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).family(semibold()).color(HEAD)
}

fn fonts(ctx: &egui::Context) {
    use eframe::epaint::text::FontTweak;
    use std::sync::Arc;
    let mut defs = egui::FontDefinitions::default();
    let icon_tweak = FontTweak {
        scale: 1.18,
        y_offset_factor: -0.01,
        hinting: Some(false),
        subpixel_binning: Some(true),
        ..FontTweak::default()
    };
    let data = |bytes: &'static [u8]| Arc::new(egui::FontData::from_static(bytes));
    defs.font_data
        .insert("inter".into(), data(include_bytes!("../assets/fonts/Inter-Regular.ttf")));
    defs.font_data.insert(
        "inter-semibold".into(),
        data(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
    );
    defs.font_data.insert(
        "phosphor".into(),
        Arc::new(
            egui::FontData::from_static(include_bytes!("../assets/fonts/Phosphor-Bold.ttf"))
                .tweak(icon_tweak),
        ),
    );
    let fallbacks = defs
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let family = |first: &str| {
        let mut f = vec![first.to_string()];
        f.extend(fallbacks.iter().cloned());
        f.push("phosphor".into());
        f
    };
    defs.families.insert(FontFamily::Proportional, family("inter"));
    defs.families.insert(semibold(), family("inter-semibold"));
    if let Some(mono) = defs.families.get_mut(&FontFamily::Monospace) {
        mono.push("phosphor".into());
    }
    ctx.set_fonts(defs);
}

fn text_rendering(t: &mut eframe::epaint::text::TextOptions) {
    t.color_transfer_function = eframe::epaint::FontColorTransferFunction::Gamma(0.8);
}

pub fn apply(ctx: &egui::Context) {
    fonts(ctx);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::new(26.0, semibold())),
            (TextStyle::Body, FontId::new(15.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(15.5, FontFamily::Proportional)),
            (TextStyle::Small, FontId::new(13.0, FontFamily::Proportional)),
            (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = egui::vec2(8.0, 8.0);
        s.button_padding = egui::vec2(13.0, 7.0);
        s.interact_size.y = 32.0;
        s.combo_width = 220.0;
        s.text_edit_width = 320.0;
        s.window_margin = Margin::same(20);
        s.menu_margin = Margin::same(6);
        // Solid, always-drawn scroll bars. egui's default floating bars fade to fully
        // invisible when idle, which made long lists look like they simply ended.
        s.scroll = egui::style::ScrollStyle::solid();
        s.scroll.bar_width = 8.0;
        s.scroll.bar_outer_margin = 4.0;

        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = None;
        v.panel_fill = BG;
        text_rendering(&mut v.text_options);
        v.window_fill = PANEL;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_shadow = egui::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: Color32::from_black_alpha(110),
        };
        v.popup_shadow = egui::Shadow {
            offset: [0, 4],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(100),
        };
        v.extreme_bg_color = WELL;
        v.faint_bg_color = PANEL;
        v.code_bg_color = RAISED;
        v.text_edit_bg_color = Some(WELL);
        v.hyperlink_color = TEXT;
        v.warn_fg_color = TEXT;
        v.error_fg_color = TEXT;
        v.selection.bg_fill = Color32::from_rgb(78, 78, 86);
        v.selection.stroke = Stroke::new(1.0, WHITE);
        v.striped = false;
        v.indent_has_left_vline = false;
        v.handle_shape = egui::style::HandleShape::Circle;
        let r = CornerRadius::same(6);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = PANEL;
        w.noninteractive.weak_bg_fill = PANEL;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;
        // `bg_fill` is what egui paints scroll-bar handles with; keep it brighter than the
        // button surface so a long list always shows where it is scrolled to.
        w.inactive.bg_fill = Color32::from_rgb(58, 58, 64);
        w.inactive.weak_bg_fill = RAISED;
        w.inactive.bg_stroke = Stroke::new(1.0, LINE);
        w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        w.inactive.corner_radius = r;
        w.hovered.bg_fill = HOVER;
        w.hovered.weak_bg_fill = HOVER;
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::from_rgb(88, 88, 96));
        w.hovered.fg_stroke = Stroke::new(1.5, WHITE);
        w.hovered.corner_radius = r;
        w.hovered.expansion = 0.0;
        w.active.bg_fill = Color32::from_rgb(56, 56, 62);
        w.active.weak_bg_fill = Color32::from_rgb(56, 56, 62);
        w.active.bg_stroke = Stroke::new(1.0, WHITE);
        w.active.fg_stroke = Stroke::new(1.5, WHITE);
        w.active.corner_radius = r;
        w.active.expansion = 0.0;
        w.open = w.active;
    });
}

pub fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.to_string())
            .family(semibold())
            .color(BLACK),
    )
    .fill(WHITE)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(6))
    .min_size(egui::vec2(104.0, 32.0))
}

pub fn primary_large(text: &str) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.to_string())
            .family(semibold())
            .color(BLACK)
            .size(15.0),
    )
    .fill(WHITE)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(7))
    .min_size(egui::vec2(132.0, 38.0))
}

pub fn secondary(text: &str) -> egui::Button<'static> {
    egui::Button::new(text.to_string())
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(CornerRadius::same(6))
        .min_size(egui::vec2(0.0, 32.0))
}

pub fn secondary_large(text: &str) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.to_string())
            .family(semibold())
            .color(HEAD)
            .size(14.5),
    )
    .fill(RAISED)
    .stroke(Stroke::new(1.0, LINE))
    .corner_radius(CornerRadius::same(7))
    .min_size(egui::vec2(0.0, 38.0))
}

/// Active toggle pill (e.g. Offline isolation ON): high-contrast outlined/filled monochrome.
pub fn active_pill_large(text: &str) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(text.to_string())
            .family(semibold())
            .color(HEAD)
            .size(14.5),
    )
    .fill(HOVER)
    .stroke(Stroke::new(1.5, WHITE))
    .corner_radius(CornerRadius::same(7))
    .min_size(egui::vec2(0.0, 38.0))
}

pub fn muted(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(MUTED)
}

pub fn small(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(MUTED).small()
}

pub fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(bold(text).size(16.5));
    ui.add_space(4.0);
}

pub fn row(ui: &mut egui::Ui, label: &str, hint: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() * 0.46).clamp(200.0, 380.0));
            ui.label(label);
            if !hint.is_empty() {
                ui.label(small(hint));
            }
        });
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), control);
    });
    ui.add_space(4.0);
}

pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1.0, CARD_LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_max_width(ui.available_width());
            add(ui);
        });
}
