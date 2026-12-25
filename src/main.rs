#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod canvas;
mod mcp;
mod platform_files;
mod theme;
mod updater;
mod viewport;

use std::path::PathBuf;

#[cfg(target_os = "macos")]
const APP_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/macos-app-icon.png"));
#[cfg(not(target_os = "macos"))]
const APP_ICON: &[u8] = include_bytes!("../assets/LevelCreator.png");

fn main() -> eframe::Result {
    if mcp::handle_cli() {
        return Ok(());
    }
    if !app::MAC_APP_STORE
        && let Some(result) = updater::apply_update_cli()
    {
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let _open_files: platform_files::OpenFilesGuard = platform_files::install();
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let settings = app::Settings::load();
    let window_placement = settings.window_placement();
    let options = eframe::NativeOptions {
        viewport: window_placement
            .viewport()
            .with_app_id("io.ldtk.rust-port")
            .with_icon(
                eframe::icon_data::from_png_bytes(APP_ICON).expect("bundled Level Creator icon"),
            )
            .with_title("Level Creator"),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: app::native_gpu_config(settings.bool("useBestGPU")),
        #[cfg(target_os = "macos")]
        event_loop_builder: Some(Box::new(platform_files::configure_quit)),
        ..Default::default()
    };
    eframe::run_native(
        "Level Creator",
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::EditorApp::new(
                cc,
                path,
                settings,
                window_placement,
            )))
        }),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_binary_enables_a_platform_gpu_backend() {
        let backends = eframe::wgpu::Instance::enabled_backend_features();
        #[cfg(target_os = "macos")]
        assert!(backends.contains(eframe::wgpu::Backends::METAL));
        #[cfg(target_os = "windows")]
        assert!(backends.contains(eframe::wgpu::Backends::DX12));
        #[cfg(target_os = "linux")]
        assert!(backends.contains(eframe::wgpu::Backends::VULKAN));
    }
}
