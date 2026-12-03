fn main() {
    println!("cargo:rerun-if-changed=web/theme.css");
    if std::env::var_os("CARGO_FEATURE_UI").is_some() {
        let mut palette = String::new();
        for line in include_str!("web/theme.css").lines() {
            let Some(role) = line.trim().strip_prefix("--") else {
                continue;
            };
            let (name, value) = role.split_once(':').expect("CSS color role");
            let hex = value
                .trim()
                .trim_end_matches(';')
                .strip_prefix('#')
                .expect("hex color");
            assert_eq!(hex.len(), 6, "expected #RRGGBB for {name}");
            let rgb = u32::from_str_radix(hex, 16).expect("sRGB color");
            let constant = name.replace('-', "_").to_ascii_uppercase();
            palette.push_str(&format!(
                "pub const {constant}: Color32 = Color32::from_rgb({}, {}, {});\n",
                rgb >> 16,
                (rgb >> 8) & 255,
                rgb & 255
            ));
        }
        let dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        std::fs::write(dir.join("palette.rs"), palette).expect("write shared palette");
    }
    println!("cargo:rerun-if-changed=branding/emwebshare.ico");
    println!("cargo:rerun-if-changed=branding/windows.rc");
    if std::env::var_os("CARGO_FEATURE_UI").is_some()
        && std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu")
    {
        let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("icon.o");
        let status = std::process::Command::new(if cfg!(windows) {
            "windres"
        } else {
            "x86_64-w64-mingw32-windres"
        })
        .args([
            "-I",
            "branding",
            "-i",
            "branding/windows.rc",
            "-O",
            "coff",
            "-o",
        ])
        .arg(&output)
        .status()
        .expect("run MinGW windres");
        assert!(status.success(), "could not compile Windows icon");
        println!("cargo:rustc-link-arg-bin=emwebshare={}", output.display());
    }
}
