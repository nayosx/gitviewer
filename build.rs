use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let assets_dir = manifest_dir.join("assets");
    let icon_path = assets_dir.join("icon.ico");
    assert!(
        icon_path.is_file(),
        "No se encontró el icono en {}",
        icon_path.display()
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("app.rc");
    let res_obj_path = out_dir.join("app_icon.o");

    let rc_content = concat!(
        "1 ICON \"icon.ico\"\n",
        "\n",
        "1 VERSIONINFO\n",
        "FILEVERSION 1,16,14,2026\n",
        "PRODUCTVERSION 1,16,14,2026\n",
        "FILEFLAGSMASK 0x3fL\n",
        "FILEFLAGS 0x0L\n",
        "FILEOS 0x40004L\n",
        "FILETYPE 0x1L\n",
        "FILESUBTYPE 0x0L\n",
        "BEGIN\n",
        "    BLOCK \"StringFileInfo\"\n",
        "    BEGIN\n",
        "        BLOCK \"040904b0\"\n",
        "        BEGIN\n",
        "            VALUE \"FileDescription\", \"GitViewerRust\"\n",
        "            VALUE \"FileVersion\", \"1.16.14.2026\"\n",
        "            VALUE \"InternalName\", \"GitViewerRust\"\n",
        "            VALUE \"OriginalFilename\", \"GitViewerRust.exe\"\n",
        "            VALUE \"ProductName\", \"GitViewerRust\"\n",
        "            VALUE \"ProductVersion\", \"1.16.14.2026\"\n",
        "        END\n",
        "    END\n",
        "    BLOCK \"VarFileInfo\"\n",
        "    BEGIN\n",
        "        VALUE \"Translation\", 0x0409, 1200\n",
        "    END\n",
        "END\n",
    );
    fs::write(&rc_path, rc_content).expect("No se pudo escribir app.rc");

    let status = Command::new("windres")
        .current_dir(&assets_dir)
        .arg("-I")
        .arg(&assets_dir)
        .arg("-i")
        .arg(&rc_path)
        .arg("-o")
        .arg(&res_obj_path)
        .arg("-O")
        .arg("coff")
        .status()
        .expect(
            "No se pudo ejecutar windres (requerido para incrustar assets/icon.ico en Windows)",
        );

    assert!(
        status.success(),
        "windres falló con código {:?}",
        status.code()
    );

    println!("cargo:rustc-link-arg-bins={}", res_obj_path.display());
}
