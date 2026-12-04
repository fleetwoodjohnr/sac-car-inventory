// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let has = |flag: &str| std::env::args().any(|a| a == flag);
    // `--self-test` (with SAC_DATA_DIR set): open and migrate the database, check it, fill a
    // Buyer's Guide, start the server and exit. Release CI runs it on every package.
    if has("--self-test") {
        std::process::exit(sac_lib::self_test());
    }
    // `--headless`: the server only, no window or tray (a spare PC, or a service).
    if has("--headless") {
        std::process::exit(sac_lib::headless());
    }
    // `--background`: start in the tray (used by launch at login).
    sac_lib::run(has("--background"));
}
