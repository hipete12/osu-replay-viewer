//! osu!lazer-inspired look: HSL overlay palette (`OverlayColourProvider`), accent colours from
//! `OsuColour`, Inter typography and reusable card/tile widgets.

use crate::analysis::judge::Judgement;
use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Stroke, Vec2};
use std::sync::Arc;

pub fn hsl(h: f32, s: f32, l: f32) -> Color32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h / 60.0) % 6.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    Color32::from_rgb(((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8)
}

pub fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Overlay colours for a given hue, mirroring osu!lazer's `OverlayColourProvider`.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub hue: f32,
    pub colour0: Color32,
    pub colour1: Color32,
    pub colour2: Color32,
    pub colour3: Color32,
    pub highlight1: Color32,
    pub content1: Color32,
    pub content2: Color32,
    pub light1: Color32,
    pub light2: Color32,
    pub light3: Color32,
    pub light4: Color32,
    pub dark1: Color32,
    pub dark2: Color32,
    pub dark3: Color32,
    pub dark4: Color32,
    pub dark5: Color32,
    pub dark6: Color32,
    pub foreground1: Color32,
    pub background1: Color32,
    pub background2: Color32,
    pub background3: Color32,
    pub background4: Color32,
    pub background5: Color32,
    pub background6: Color32,
}

impl Palette {
    pub fn new(hue: f32) -> Self {
        let c = |s, l| hsl(hue, s, l);
        Self {
            hue,
            colour0: c(1.0, 0.8),
            colour1: c(1.0, 0.7),
            colour2: c(0.8, 0.6),
            colour3: c(0.6, 0.5),
            highlight1: c(1.0, 0.7),
            content1: c(0.4, 1.0),
            content2: c(0.4, 0.9),
            light1: c(0.4, 0.8),
            light2: c(0.4, 0.75),
            light3: c(0.4, 0.7),
            light4: c(0.4, 0.5),
            dark1: c(0.2, 0.35),
            dark2: c(0.2, 0.3),
            dark3: c(0.2, 0.25),
            dark4: c(0.2, 0.2),
            dark5: c(0.2, 0.15),
            dark6: c(0.2, 0.1),
            foreground1: c(0.1, 0.6),
            background1: c(0.1, 0.4),
            background2: c(0.1, 0.3),
            background3: c(0.1, 0.25),
            background4: c(0.1, 0.2),
            background5: c(0.1, 0.15),
            background6: c(0.1, 0.1),
        }
    }
}

// Accent colours (OsuColour).
pub const PINK: Color32 = Color32::from_rgb(0xff, 0x66, 0xaa);
pub const PINK_LIGHT: Color32 = Color32::from_rgb(0xff, 0x99, 0xcc);
pub const BLUE: Color32 = Color32::from_rgb(0x66, 0xcc, 0xff);
pub const BLUE_DARK: Color32 = Color32::from_rgb(0x44, 0xaa, 0xdd);
pub const GREEN: Color32 = Color32::from_rgb(0x88, 0xb3, 0x00);
pub const GREEN_LIGHT: Color32 = Color32::from_rgb(0xb3, 0xd9, 0x44);
pub const YELLOW: Color32 = Color32::from_rgb(0xff, 0xcc, 0x22);
pub const ORANGE: Color32 = Color32::from_rgb(0xff, 0x99, 0x66);
pub const RED: Color32 = Color32::from_rgb(0xed, 0x11, 0x21);
pub const RED_LIGHT: Color32 = Color32::from_rgb(0xff, 0x5a, 0x5a);
pub const PURPLE: Color32 = Color32::from_rgb(0x88, 0x66, 0xee);
pub const LIME: Color32 = Color32::from_rgb(0x82, 0xff, 0x05);

pub fn judgement_colour(j: Judgement) -> Color32 {
    match j {
        Judgement::Great => BLUE,
        Judgement::Ok => GREEN_LIGHT,
        Judgement::Meh => YELLOW,
        Judgement::Miss => RED,
    }
}

pub fn rank_colour(rank: &str) -> Color32 {
    match rank {
        "X" | "XH" => hex(0xde31ae),
        "S" | "SH" => hex(0x02b5c3),
        "A" => hex(0x88da20),
        "B" => hex(0xe3b130),
        "C" => hex(0xff8e5d),
        "D" => hex(0xff5a5a),
        _ => hex(0x3f3f3f),
    }
}

/// osu!lazer star difficulty gradient.
pub fn star_colour(stars: f64) -> Color32 {
    const STOPS: [(f64, u32); 11] = [
        (0.1, 0xaaaaaa),
        (0.1, 0x4290fb),
        (1.25, 0x4fc0ff),
        (2.0, 0x4fffd5),
        (2.5, 0x7cff4f),
        (3.3, 0xf6f05c),
        (4.2, 0xff8068),
        (4.9, 0xff4e6f),
        (5.8, 0xc645b8),
        (6.7, 0x6563de),
        (7.7, 0x18158e),
    ];
    if stars < STOPS[0].0 {
        return hex(STOPS[0].1);
    }
    for w in STOPS.windows(2) {
        let (a, ca) = w[0];
        let (b, cb) = w[1];
        if stars < b {
            let t = if b > a { ((stars - a) / (b - a)) as f32 } else { 1.0 };
            return lerp_colour(hex(ca), hex(cb), t);
        }
    }
    Color32::BLACK
}

pub fn lerp_colour(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

pub fn with_alpha(c: Color32, alpha: f32) -> Color32 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (a as f32 * alpha.clamp(0.0, 1.0)) as u8)
}

pub fn darken(c: Color32, factor: f32) -> Color32 {
    let f = factor.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied((c.r() as f32 * f) as u8, (c.g() as f32 * f) as u8, (c.b() as f32 * f) as u8, c.a())
}

pub const FONT_MEDIUM: &str = "medium";
pub const FONT_SEMIBOLD: &str = "semibold";
pub const FONT_BOLD: &str = "bold";

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_MEDIUM.into()))
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_SEMIBOLD.into()))
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(FONT_BOLD.into()))
}
pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Installs Inter (bundled, OFL) and optionally a user-provided font as the primary face.
pub fn install_fonts(ctx: &egui::Context, custom_font: &str) -> Option<String> {
    let mut fonts = FontDefinitions::default();
    let mut error = None;
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "inter-regular", include_bytes!("../../assets/fonts/Inter-Regular.ttf"));
    add(&mut fonts, "inter-medium", include_bytes!("../../assets/fonts/Inter-Medium.ttf"));
    add(&mut fonts, "inter-semibold", include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"));
    add(&mut fonts, "inter-bold", include_bytes!("../../assets/fonts/Inter-Bold.ttf"));
    let fallbacks: Vec<String> = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();

    let custom = if custom_font.trim().is_empty() {
        None
    } else {
        match std::fs::read(custom_font.trim()) {
            Ok(bytes) => {
                fonts.font_data.insert("custom".into(), Arc::new(FontData::from_owned(bytes)));
                Some("custom".to_string())
            }
            Err(e) => {
                error = Some(format!("Could not load custom font: {e}"));
                None
            }
        }
    };
    let family = |primary: &str| -> Vec<String> {
        let mut v = Vec::new();
        if let Some(c) = &custom {
            v.push(c.clone());
        }
        v.push(primary.to_string());
        v.extend(fallbacks.iter().cloned());
        v
    };
    fonts.families.insert(FontFamily::Proportional, family("inter-regular"));
    fonts.families.insert(FontFamily::Name(FONT_MEDIUM.into()), family("inter-medium"));
    fonts.families.insert(FontFamily::Name(FONT_SEMIBOLD.into()), family("inter-semibold"));
    fonts.families.insert(FontFamily::Name(FONT_BOLD.into()), family("inter-bold"));
    ctx.set_fonts(fonts);
    error
}

pub fn apply_style(ctx: &egui::Context, p: &Palette, scale: f32) {
    ctx.set_zoom_factor(scale.clamp(0.6, 2.0));
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = p.background5;
    visuals.window_fill = p.background4;
    visuals.extreme_bg_color = p.background6;
    visuals.faint_bg_color = p.background4;
    visuals.code_bg_color = p.background6;
    visuals.window_stroke = Stroke::new(1.0, p.background3);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.hyperlink_color = p.highlight1;
    visuals.selection.bg_fill = with_alpha(p.colour3, 0.85);
    visuals.selection.stroke = Stroke::new(1.0, p.content1);
    visuals.override_text_color = None;
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = p.background4;
    w.noninteractive.weak_bg_fill = p.background4;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.background3);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.content2);
    w.inactive.bg_fill = p.background3;
    w.inactive.weak_bg_fill = p.background3;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, p.content1);
    w.hovered.bg_fill = p.background2;
    w.hovered.weak_bg_fill = p.background2;
    w.hovered.bg_stroke = Stroke::new(1.0, p.light4);
    w.hovered.fg_stroke = Stroke::new(1.5, p.content1);
    w.active.bg_fill = p.colour3;
    w.active.weak_bg_fill = p.colour3;
    w.active.bg_stroke = Stroke::new(1.0, p.highlight1);
    w.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.open = w.active;
    for wv in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        wv.corner_radius = CornerRadius::same(6);
    }
    ctx.set_visuals(visuals);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.slider_width = 180.0;
        s.spacing.interact_size.y = 24.0;
        use egui::TextStyle::*;
        s.text_styles.insert(Body, regular(14.0));
        s.text_styles.insert(Button, medium(14.0));
        s.text_styles.insert(Small, regular(11.5));
        s.text_styles.insert(Heading, bold(22.0));
        s.text_styles.insert(Monospace, FontId::monospace(13.0));
    });
}

/// A rounded content card (lazer-style section container).
pub fn card(p: &Palette) -> egui::Frame {
    egui::Frame::new().fill(p.background4).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(12))
}

pub fn card_dark(p: &Palette) -> egui::Frame {
    egui::Frame::new().fill(p.background5).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(12))
}

pub fn section_title(ui: &mut egui::Ui, p: &Palette, text: &str) {
    ui.label(RichText::new(text).font(bold(16.0)).color(p.content1));
}

pub fn subtle(p: &Palette, text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(p.foreground1).font(regular(12.5))
}

/// Big value + small caption tile (like the statistics on lazer's results screen).
pub fn stat_tile(ui: &mut egui::Ui, p: &Palette, caption: &str, value: &str, colour: Color32, tooltip: &str) {
    let resp = egui::Frame::new()
        .fill(p.background5)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(110.0);
            ui.vertical(|ui| {
                ui.label(RichText::new(caption.to_uppercase()).font(semibold(10.5)).color(p.light3));
                ui.label(RichText::new(value).font(bold(22.0)).color(colour));
            });
        })
        .response;
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip);
    }
}

/// Pill-shaped badge (mods, statuses).
pub fn pill(ui: &mut egui::Ui, text: &str, fill: Color32, text_colour: Color32) {
    egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(text).font(bold(12.0)).color(text_colour));
    });
}

pub fn mod_colour(acronym: &str) -> Color32 {
    match acronym.split_whitespace().next().unwrap_or("") {
        "EZ" | "NF" | "HT" | "DC" => hex(0xb2ff66),
        "HR" | "SD" | "PF" | "DT" | "NC" | "HD" | "FL" => hex(0xff6666),
        "RX" | "AP" | "SO" | "AT" | "CN" => hex(0x66ccff),
        "DA" | "CL" | "MR" => hex(0x8866ee),
        _ => hex(0xaaaaaa),
    }
}

/// Combined mean hit error tile (offset calibration); nothing when there's no data.
pub fn offset_tile(ui: &mut egui::Ui, p: &Palette, estimate: Option<crate::analysis::offset::OffsetEstimate>) {
    let Some(e) = estimate else { return };
    let value = if e.replays > 1 || e.hits > 1 { format!("{:+.1} ± {:.1} ms", e.mean, e.ci95) } else { format!("{:+.1} ms", e.mean) };
    let tip = format!("Hit-weighted mean error over {} replays ({} hits), 95% interval. Negative = early. DT/HT converted to real time.", e.replays, e.hits);
    stat_tile(ui, p, "Mean hit error", &value, if e.mean.abs() > e.ci95.max(1.0) { YELLOW } else { p.content1 }, &tip);
    ui.label(subtle(p, format!("{} replays · {} hits", e.replays, e.hits)));
}
