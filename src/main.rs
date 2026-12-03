#[cfg(not(target_os = "android"))]
fn main() -> eframe::Result<()> {
    emwebshare::desktop()
}

#[cfg(target_os = "android")]
fn main() {}
