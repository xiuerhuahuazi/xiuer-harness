fn main() {
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => {
            println!("cargo:rerun-if-changed=src/vault.m");
            println!("cargo:rerun-if-changed=src/network.m");
            println!("cargo:rustc-link-lib=framework=SystemConfiguration");
            cc::Build::new()
                .file("src/vault.m")
                .file("src/network.m")
                .flag("-fobjc-arc")
                .compile("vault");
            println!("cargo:rustc-link-lib=framework=Security");
            println!("cargo:rustc-link-lib=framework=AppKit");
        }
        Ok("windows") => {
            println!("cargo:rerun-if-changed=src/vault.c");
            println!("cargo:rerun-if-changed=src/network.c");
            println!("cargo:rustc-link-lib=winhttp");
            cc::Build::new()
                .file("src/vault.c")
                .file("src/network.c")
                .flag_if_supported("/utf-8")
                .compile("vault");
            println!("cargo:rustc-link-lib=credui");
            println!("cargo:rustc-link-lib=advapi32");
            println!("cargo:rustc-link-lib=user32");
        }
        _ => panic!("Unsupported desktop platform"),
    }
    // Resolve the developer toolchain once, never from a selected project at runtime.
    if std::env::var("PROFILE").as_deref() == Ok("debug") {
        // Only the workbench integration test links this archive.
        let mut probe = cc::Build::new();
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
            probe
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .file("tests/native/pinyin.m")
                .file("tests/native/dialogs.m");
        } else {
            probe
                .cpp(true)
                .flag_if_supported("/EHsc")
                .flag_if_supported("/utf-8")
                .file("tests/native/dialogs.cpp");
        }
        println!("cargo:rerun-if-changed=tests/native");
        probe.cargo_metadata(false).compile("xiuer_acceptance");
        let node = std::process::Command::new("node")
            .args(["--print", "process.execPath"])
            .env_remove("NODE_OPTIONS")
            .env_remove("NODE_PATH")
            .output()
            .expect("Node.js is required to build the offline adapter");
        assert!(node.status.success());
        let path = String::from_utf8(node.stdout).unwrap();
        println!("cargo:rustc-env=XIUER_DEV_NODE={}", path.trim());
    }
    // Avoid time-dependent PE timestamps and debug IDs in the unsigned MSVC release.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("PROFILE").as_deref() == Ok("release")
    {
        println!("cargo::rustc-link-arg-bin=xiuer-desktop=/Brepro");
    }
    tauri_build::build();
}
