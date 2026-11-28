//! Per-chart style toolbox: a ⚙ button in each chart's title row opens a popup to change series colours,
//! point sizes / line widths, visibility, the chart height, legend and grid. Overrides live in
//! `Settings::chart_styles`; anything not overridden keeps the chart's built-in default.

use super::theme::{self, Palette};
use crate::settings::{ChartStyle, SeriesStyle};
use egui::{Color32, RichText};
use egui_plot::Plot;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Size = point radius (px).
    Points,
    /// Size = line width (px).
    Line,
    /// Size = bar width (fraction of the bin).
    Bars,
    /// Horizontal/vertical reference lines; size = line width (px).
    Marker,
}

impl Kind {
    fn size_range(self) -> std::ops::RangeInclusive<f32> {
        match self {
            Kind::Points => 0.5..=10.0,
            Kind::Line | Kind::Marker => 0.5..=8.0,
            Kind::Bars => 0.1..=1.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Series {
    pub name: &'static str,
    pub colour: Color32,
    pub size: f32,
    pub kind: Kind,
    pub visible: bool,
    /// False when the series takes its colours from other series (e.g. hit window lines).
    pub has_colour: bool,
}

/// A chart's id, title and default look.
pub struct ChartDef {
    id: &'static str,
    title: String,
    height: f32,
    legend: bool,
    /// Custom-drawn panel: no height / legend / grid options.
    panel: bool,
    series: Vec<Series>,
}

impl ChartDef {
    pub fn new(id: &'static str, title: impl Into<String>, height: f32) -> Self {
        ChartDef { id, title: title.into(), height, legend: false, panel: false, series: Vec::new() }
    }
    /// A custom-drawn live panel (only series options apply).
    pub fn panel(id: &'static str, title: impl Into<String>) -> Self {
        ChartDef { panel: true, ..Self::new(id, title, 0.0) }
    }
    pub fn legend(mut self) -> Self {
        self.legend = true;
        self
    }
    fn add(mut self, name: &'static str, colour: Color32, size: f32, kind: Kind) -> Self {
        self.series.push(Series { name, colour, size, kind, visible: true, has_colour: true });
        self
    }
    /// The series added last has no colour of its own.
    pub fn no_colour(mut self) -> Self {
        if let Some(s) = self.series.last_mut() {
            s.has_colour = false;
        }
        self
    }
    /// Hides the series added last unless the user turns it on.
    pub fn off(mut self) -> Self {
        if let Some(s) = self.series.last_mut() {
            s.visible = false;
        }
        self
    }
    pub fn points(self, name: &'static str, colour: Color32, radius: f32) -> Self {
        self.add(name, colour, radius, Kind::Points)
    }
    pub fn line(self, name: &'static str, colour: Color32, width: f32) -> Self {
        self.add(name, colour, width, Kind::Line)
    }
    pub fn bars(self, name: &'static str, colour: Color32, width: f32) -> Self {
        self.add(name, colour, width, Kind::Bars)
    }
    pub fn marker(self, name: &'static str, colour: Color32, width: f32) -> Self {
        self.add(name, colour, width, Kind::Marker)
    }
}

/// Resolved style for drawing one chart.
pub struct Chart {
    def: ChartDef,
    style: ChartStyle,
}

impl Chart {
    fn series(&self, name: &str) -> (Option<&Series>, Option<&SeriesStyle>) {
        (self.def.series.iter().find(|s| s.name == name), self.style.series.get(name))
    }
    /// Colour of a series (its default if not overridden).
    pub fn colour(&self, name: &str) -> Color32 {
        match self.series(name) {
            (_, Some(SeriesStyle { colour: Some(c), .. })) => Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]),
            (Some(s), _) => s.colour,
            _ => Color32::GRAY,
        }
    }
    /// Point radius / line width / bar width of a series.
    pub fn size(&self, name: &str) -> f32 {
        match self.series(name) {
            (_, Some(SeriesStyle { size: Some(v), .. })) => *v,
            (Some(s), _) => s.size,
            _ => 1.0,
        }
    }
    pub fn shown(&self, name: &str) -> bool {
        match self.series(name) {
            (_, Some(SeriesStyle { visible: Some(v), .. })) => *v,
            (Some(s), _) => s.visible,
            _ => true,
        }
    }
    pub fn height(&self) -> f32 {
        self.style.height.unwrap_or(self.def.height)
    }
    /// `Plot` with this chart's height, legend and grid applied.
    pub fn plot(&self, id: impl std::hash::Hash + std::fmt::Debug) -> Plot<'static> {
        let mut plot = Plot::new(id).height(self.height()).show_grid(!self.style.hide_grid);
        if self.def.legend && !self.style.hide_legend {
            plot = plot.legend(egui_plot::Legend::default());
        }
        plot
    }
}

const SWATCHES: [Color32; 10] = [
    theme::PINK,
    theme::BLUE,
    theme::YELLOW,
    theme::GREEN_LIGHT,
    theme::PURPLE,
    theme::ORANGE,
    theme::RED,
    Color32::WHITE,
    Color32::from_gray(150),
    Color32::from_gray(70),
];

/// Draws the chart's title row with a ⚙ button and, when open, the style popup. Returns the resolved style.
pub fn title(ui: &mut egui::Ui, p: &Palette, styles: &mut BTreeMap<String, ChartStyle>, def: ChartDef) -> Chart {
    let label = def.title.clone();
    let mut chart = None;
    egui::Sides::new().show(ui, |ui| theme::section_title(ui, p, &label), |ui| chart = Some(button(ui, p, styles, def)));
    chart.expect("sides ran")
}

/// A style with no button (for panels without style options).
pub fn button_less(def: ChartDef) -> Chart {
    Chart { def, style: ChartStyle::default() }
}

/// Just the ⚙ button and its popup (for places that draw their own title row).
pub fn button(ui: &mut egui::Ui, p: &Palette, styles: &mut BTreeMap<String, ChartStyle>, def: ChartDef) -> Chart {
    let mut style = styles.get(def.id).cloned().unwrap_or_default();
    let mut changed = false;
    let button = ui.add(egui::Button::new(RichText::new("⚙").size(13.0).color(p.light3)).frame(false)).on_hover_text("Chart style");
    // Developer hook for screenshots: ORV_CHART_STYLE=<chart id> opens that chart's popup once.
    let forced_key = egui::Id::unique(("chart-style-forced", def.id));
    let force_open = std::env::var("ORV_CHART_STYLE").is_ok_and(|v| v == def.id) && !ui.ctx().memory(|m| m.data.get_temp::<bool>(forced_key).unwrap_or(false));
    if force_open {
        ui.ctx().memory_mut(|m| m.data.insert_temp(forced_key, true));
    }
    let popup_id = egui::Popup::default_response_id(&button);
    egui::Popup::from_toggle_button_response(&button)
        .open_memory(force_open.then_some(egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .show(|ui| {
            changed |= editor(ui, p, &def, &mut style, popup_id);
        });
    if changed {
        if style == ChartStyle::default() {
            styles.remove(def.id);
        } else {
            styles.insert(def.id.to_string(), style.clone());
        }
    }
    Chart { def, style }
}

fn editor(ui: &mut egui::Ui, p: &Palette, def: &ChartDef, style: &mut ChartStyle, popup_id: egui::Id) -> bool {
    let before = style.clone();
    ui.horizontal(|ui| {
        if ui.small_button("✖").on_hover_text("Close").clicked() {
            egui::Popup::close_id(ui.ctx(), popup_id);
        }
        ui.label(RichText::new(&def.title).font(theme::semibold(14.0)).color(p.content1));
    });
    ui.add_space(4.0);
    egui::Grid::new(("chart-style-grid", def.id)).num_columns(4).spacing([10.0, 6.0]).show(ui, |ui| {
        for s in &def.series {
            let entry = style.series.entry(s.name.to_string()).or_default();
            let mut shown = entry.visible.unwrap_or(s.visible);
            if ui.checkbox(&mut shown, s.name).changed() {
                entry.visible = (shown != s.visible).then_some(shown);
            }
            if !s.has_colour {
                ui.label("");
            }
            let mut colour = entry.colour.map(|c| Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])).unwrap_or(s.colour);
            let mut colour_changed = false;
            if s.has_colour {
                ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for sw in SWATCHES {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, 2.0, sw);
                    if sw == colour {
                        ui.painter().rect_stroke(rect.expand(1.0), 2.0, egui::Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Outside);
                    }
                    if resp.clicked() {
                        colour = sw;
                        colour_changed = true;
                    }
                }
                ui.add_space(4.0);
                colour_changed |= egui::widgets::color_picker::color_edit_button_srgba(ui, &mut colour, egui::widgets::color_picker::Alpha::OnlyBlend).changed();
                });
            }
            if colour_changed {
                entry.colour = (colour != s.colour).then(|| colour.to_srgba_unmultiplied());
            }
            let mut size = entry.size.unwrap_or(s.size);
            let range = s.kind.size_range();
            let speed = (*range.end() - *range.start()) / 100.0;
            if ui.add(egui::DragValue::new(&mut size).range(range).speed(speed).max_decimals(2)).on_hover_text(size_hint(s.kind)).changed() {
                entry.size = ((size - s.size).abs() > 1e-4).then_some(size);
            }
            if ui.small_button("↺").on_hover_text("Default").clicked() {
                *entry = SeriesStyle::default();
            }
            ui.end_row();
        }
    });
    // Drop untouched series entries so the stored style stays minimal.
    style.series.retain(|_, s| *s != SeriesStyle::default());
    ui.separator();
    if def.panel {
        if ui.button("Reset").on_hover_text("Back to the defaults").clicked() {
            *style = ChartStyle::default();
        }
        return *style != before;
    }
    ui.horizontal(|ui| {
        let mut h = style.height.unwrap_or(def.height);
        ui.label("Height");
        if ui.add(egui::Slider::new(&mut h, 80.0..=600.0).step_by(10.0)).changed() {
            style.height = ((h - def.height).abs() > 0.5).then_some(h);
        }
    });
    ui.horizontal(|ui| {
        if def.legend {
            let mut legend = !style.hide_legend;
            if ui.checkbox(&mut legend, "Legend").changed() {
                style.hide_legend = !legend;
            }
        }
        let mut grid = !style.hide_grid;
        if ui.checkbox(&mut grid, "Grid").changed() {
            style.hide_grid = !grid;
        }
        ui.add_space(12.0);
        if ui.button("Reset").on_hover_text("Back to the defaults").clicked() {
            *style = ChartStyle::default();
        }
    });
    *style != before
}

fn size_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Points => "Point radius",
        Kind::Line | Kind::Marker => "Line width",
        Kind::Bars => "Bar width",
    }
}
