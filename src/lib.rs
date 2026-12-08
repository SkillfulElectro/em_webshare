#[cfg(target_os = "android")]
mod android_host;
#[cfg(any(target_os = "android", test))]
mod android_text;
mod chat_editor;
mod discovery;
mod documents;
mod host_settings;
mod http3;
#[cfg(not(target_os = "android"))]
mod lan;
mod motion;
mod native_text;
mod peer;
mod peer_ui;
pub mod server;
mod session;
pub mod share;
mod signal;
mod sponsor;
mod tls;
mod toast;
#[cfg(any(target_os = "android", test))]
mod touch_input;
mod ui;
mod updates;
mod widgets;

use std::path::PathBuf;

pub(crate) const PROJECT_URL: &str = "https://github.com/SkillfulElectro/em_webshare";

pub(crate) fn source_url() -> String {
    match (option_env!("EMWS_REPOSITORY"), option_env!("GITHUB_SHA")) {
        (Some(repo), Some(revision)) => format!("https://github.com/{repo}/tree/{revision}"),
        (Some(repo), None) => format!("https://github.com/{repo}"),
        (None, _) => PROJECT_URL.to_owned(),
    }
}

fn icon() -> eframe::egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../branding/emwebshare.png"))
        .expect("bundled launcher icon is a PNG")
}

fn launch(dir: PathBuf, options: eframe::NativeOptions) -> eframe::Result<()> {
    eframe::run_native(
        "EMWebShare",
        options,
        Box::new(move |cc| Ok(Box::new(ui::Dashboard::new(cc, dir)?))),
    )
}

#[cfg(not(target_os = "android"))]
pub fn desktop() -> eframe::Result<()> {
    let dir = directories::ProjectDirs::from("", "FC", "EMWebShare").ok_or_else(|| {
        eframe::Error::AppCreation(std::io::Error::other("No application data directory").into())
    })?;
    launch(
        dir.data_local_dir().into(),
        eframe::NativeOptions {
            viewport: eframe::egui::ViewportBuilder::default()
                .with_icon(icon())
                .with_inner_size([1280., 720.])
                .with_min_inner_size([320., 420.])
                // The app paints its own title bar in the UI colors, so the
                // window looks the same on Linux, macOS and Windows.
                .with_decorations(false),
            ..Default::default()
        },
    )
}

#[cfg(target_os = "android")]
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
