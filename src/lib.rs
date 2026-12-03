#[cfg(all(target_os = "android", feature = "ui"))]
mod android_host;
#[cfg(feature = "ui")]
mod documents;
#[cfg(any(feature = "ui", test))]
mod host_settings;
mod lan;
#[cfg(any(feature = "ui", test))]
mod peer;
#[cfg(feature = "ui")]
mod peer_ui;
pub mod server;
#[cfg(feature = "ui")]
mod session;
pub mod share;
#[cfg(feature = "ui")]
mod sponsor;
mod tls;
#[cfg(feature = "ui")]
mod ui;
#[cfg(any(feature = "ui", test))]
mod updates;
#[cfg(feature = "ui")]
mod widgets;

#[cfg(feature = "ui")]
use std::path::PathBuf;

#[cfg(feature = "ui")]
fn icon() -> eframe::egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../branding/emwebshare.png"))
        .expect("bundled launcher icon is a PNG")
}

#[cfg(feature = "ui")]
fn launch(dir: PathBuf, options: eframe::NativeOptions) -> eframe::Result<()> {
    eframe::run_native(
        "EMWebShare",
        options,
        Box::new(move |cc| Ok(Box::new(ui::Dashboard::new(cc, dir)?))),
    )
}

#[cfg(all(feature = "ui", not(target_os = "android")))]
pub fn desktop() -> eframe::Result<()> {
    let dir = directories::ProjectDirs::from("", "FC", "EMWebShare").ok_or_else(|| {
        eframe::Error::AppCreation(std::io::Error::other("No application data directory").into())
    })?;
    launch(
        dir.data_local_dir().into(),
        eframe::NativeOptions {
            viewport: eframe::egui::ViewportBuilder::default()
                .with_icon(icon())
                .with_inner_size([780., 680.])
                .with_min_inner_size([320., 420.]),
            ..Default::default()
        },
    )
}

#[cfg(all(feature = "ui", target_os = "android"))]
#[no_mangle]
fn android_main(app: android_activity::AndroidApp) {
    if let Some(dir) = app.internal_data_path() {
        if let Err(e) = launch(
            dir,
            eframe::NativeOptions {
                android_app: Some(app),
                ..Default::default()
            },
        ) {
            eprintln!("{e}");
        }
    }
}
