//! Pone el icono y los datos de versión en el .exe, con `windres`.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/brisa.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let out = var("OUT_DIR");
    let icon = Path::new(&var("CARGO_MANIFEST_DIR")).join("assets/brisa.ico").to_string_lossy().replace('\\', "/");
    let (version, numbers) = (var("CARGO_PKG_VERSION"), ["MAJOR", "MINOR", "PATCH"].map(|p| var(&format!("CARGO_PKG_VERSION_{p}"))).join(","));
    let text = format!(
        r#"#pragma code_page(65001)
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 1
{{
  BLOCK "StringFileInfo" {{
    BLOCK "0C0A04B0" {{
      VALUE "FileDescription", "Brisa"
      VALUE "ProductName", "Brisa"
      VALUE "CompanyName", "Emi Montes y Leonardo Mack"
      VALUE "LegalCopyright", "© 2026 Emi Montes y Leonardo Mack"
      VALUE "OriginalFilename", "brisa.exe"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    }}
  }}
  BLOCK "VarFileInfo" {{ VALUE "Translation", 0x0C0A, 1200 }}
}}
"#
    );
    let (script, object) = (format!("{out}/brisa.rc"), format!("{out}/brisa-icono.o"));
    std::fs::write(&script, text).expect("no se pudo escribir brisa.rc");
    let tool = if var("TARGET") == "x86_64-pc-windows-gnu" && !cfg!(windows) { "x86_64-w64-mingw32-windres" } else { "windres" };
    match Command::new(tool).args([&script, "-O", "coff", "-o", &object]).status() {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={object}"),
        _ => println!("cargo:warning=Sin {tool}: el .exe quedará sin icono"),
    }
}
