fn main() {
    // Resolve the developer toolchain once, never from a selected project at runtime.
    if std::env::var("PROFILE").as_deref() == Ok("debug") {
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
