fn main() {
    // Avoid time-dependent PE timestamps and debug IDs in the unsigned MSVC release.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        && std::env::var("PROFILE").as_deref() == Ok("release")
    {
        println!("cargo::rustc-link-arg-bin=xiuer-desktop=/Brepro");
    }
    tauri_build::build();
}
