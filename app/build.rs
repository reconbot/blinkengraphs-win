// Windows 10+ compatibility in the manifest is what allows layered child windows (the Taskbar Strip).
// The icon and manifest go in one resource script: two separate .rsrc inputs don't link cleanly.
fn main() {
    let svg = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec/brand/icon.svg");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", svg.display());
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    use embed_manifest::{manifest::DpiAwareness, new_manifest};
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let manifest = new_manifest("blinkengraphs").dpi_awareness(DpiAwareness::PerMonitorV2);
    std::fs::write(out.join("app.manifest"), manifest.to_string()).unwrap();
    let svg = std::fs::read(&svg).expect("spec/brand/icon.svg: run git submodule update --init");
    std::fs::write(out.join("app.ico"), brand::Icon::parse(&svg).ico()).unwrap();
    let rc = out.join("app.rc");
    std::fs::write(
        &rc,
        format!(
            "1 ICON \"app.ico\"\n1 24 \"app.manifest\"\n{}",
            version_info()
        ),
    )
    .unwrap();
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}

/// Startup apps and Task Manager name an exe by its FileDescription, else by its file name.
/// https://learn.microsoft.com/windows/win32/menurc/versioninfo-resource
fn version_info() -> String {
    let v = env!("CARGO_PKG_VERSION");
    let n = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
    ]
    .join(",");
    format!(
        r#"1 VERSIONINFO
FILEVERSION {n},0
PRODUCTVERSION {n},0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "blinkengraphs"
      VALUE "FileDescription", "blinkengraphs"
      VALUE "FileVersion", "{v}"
      VALUE "OriginalFilename", "blinkengraphs-tray.exe"
      VALUE "ProductName", "blinkengraphs"
      VALUE "ProductVersion", "{v}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}
