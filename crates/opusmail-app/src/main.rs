#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;

use anyhow::Result;
use tracing_subscriber::EnvFilter;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("opusmail=info")),
        )
        .init();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 800.0])
            .with_title("OpusMail"),
        ..Default::default()
    };

    eframe::run_native(
        "OpusMail",
        native_options,
        Box::new(|cc| Ok(Box::new(app::OpusMailApp::new(cc)?))),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))?;
    Ok(())
}
