fn main() {
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let script = format!(
        r#"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "Mira Steam Bridge"
      VALUE "ProductName", "Mira"
      VALUE "OriginalFilename", "steam-bridge.exe"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    );
    let file = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("bridge.rc");
    std::fs::write(&file, script).unwrap();
    embed_resource::compile_for(&file, ["steam-bridge"], embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
