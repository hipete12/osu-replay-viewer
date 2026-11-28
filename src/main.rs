fn main() -> eframe::Result {
    eframe::run_simple_native("osu! replay viewer", Default::default(), |ctx, _| {
        egui::CentralPanel::default().show(ctx, |ui| ui.label("hello"));
    })
}
