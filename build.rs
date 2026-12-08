fn main() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    // Pack the complete faces, including all fallback glyphs. This also
    // keeps the downloaded fonts and their licenses directly inspectable.
    for name in [
        "NotoSans-Regular",
        "NotoSans-Bold",
        "NotoSansSymbols2-Regular",
    ] {
        let path = format!("branding/{name}.ttf");
        println!("cargo:rerun-if-changed={path}");
        let font = std::fs::read(path).expect("read bundled typeface");
        let packed = miniz_oxide::deflate::compress_to_vec(&font, 9);
        std::fs::write(out.join(format!("{name}.deflate")), packed).expect("pack bundled typeface");
    }
    println!("cargo:rerun-if-changed=branding/emwebshare.ico");
    println!("cargo:rerun-if-changed=branding/windows.rc");
    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
        let output = out.join("icon.o");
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
