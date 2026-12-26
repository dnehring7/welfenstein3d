// SPDX-FileCopyrightText: 2026 Dirk Nehring <dnehring@gmx.net>
// SPDX-License-Identifier: AGPL-3.0-only

//! Embed the Windows display manifest in the desktop executable.

fn main() -> Result<(), std::env::VarError> {
    println!("cargo:rerun-if-changed=windows.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS")? == "windows"
        && std::env::var("CARGO_CFG_TARGET_ENV")? == "msvc"
    {
        let directory = std::env::var("CARGO_MANIFEST_DIR")?;
        println!("cargo:rustc-link-arg-bin=welf-native=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=welf-native=/MANIFESTINPUT:{directory}/windows.manifest"
        );
    }
    Ok(())
}
