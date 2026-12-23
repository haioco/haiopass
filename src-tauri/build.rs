fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Embed the WinTun driver DLL next to the helper at runtime. The tun
        // crate's own build script copies it into the target dir, but NSIS/MSI
        // bundles do not pick up arbitrary sibling files, so we embed the same
        // DLL bytes (from the wintun-bindings source crate that tun depends on)
        // and write it to the config dir before creating the adapter.
        let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("x86") => "x86",
            Ok("aarch64") => "arm64",
            Ok("arm") => "arm",
            _ => "amd64",
        };
        let cargo_home = std::env::var_os("CARGO_HOME")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .map(|h| std::path::PathBuf::from(h).join(".cargo"))
            })
            .or_else(|| {
                std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cargo"))
            })
            .unwrap_or_else(|| std::path::PathBuf::from(".cargo"));
        let registry_src = cargo_home.join("registry").join("src");
        let mut found = None;
        if let Ok(indexes) = std::fs::read_dir(&registry_src) {
            'outer: for index in indexes.flatten() {
                if let Ok(crates) = std::fs::read_dir(index.path()) {
                    for krate in crates.flatten() {
                        if krate
                            .file_name()
                            .to_string_lossy()
                            .starts_with("wintun-bindings-")
                        {
                            let dll = krate
                                .path()
                                .join("wintun")
                                .join("bin")
                                .join(arch)
                                .join("wintun.dll");
                            if dll.is_file() {
                                found = Some(dll);
                                break 'outer;
                            }
                        }
                    }
                }
            }
        }
        match found {
            Some(dll) => {
                println!("cargo:rerun-if-changed={}", dll.display());
                println!("cargo:rustc-env=HAIO_WINTUN_DLL={}", dll.display());
            }
            None => {
                println!(
                    "cargo:warning=wintun.dll for {arch} not found under {}; Windows TUN will fail at runtime",
                    registry_src.display()
                );
            }
        }
    }
    tauri_build::build()
}
