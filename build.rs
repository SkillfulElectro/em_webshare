fn main() {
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
