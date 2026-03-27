mod app;
mod audio;

use app::OscilloscopticApp;

fn main() -> eframe::Result<()> {
    env_logger::init();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1024.0, 720.0])
            .with_title("Oscilloscoptic"),
        ..Default::default()
    };

    eframe::run_native(
        "Oscilloscoptic",
        options,
        Box::new(|cc| Ok(Box::new(OscilloscopticApp::new(cc)))),
    )
}
