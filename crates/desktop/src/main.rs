use colibri_agentic_ide::app::ColibriAgentApp;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Colibri Agents — Local Agentic IDE")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([1024.0, 680.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Colibri Agents",
        options,
        Box::new(|cc| Ok(Box::new(ColibriAgentApp::new(cc)))),
    )
}
