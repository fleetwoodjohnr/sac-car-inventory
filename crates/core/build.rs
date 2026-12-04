// The web app is embedded from dist/ (built by `npm run build`). A placeholder keeps the Rust
// side building and testable before the frontend is built.
fn main() {
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../dist");
    if !dist.join("index.html").exists() {
        let _ = std::fs::create_dir_all(&dist);
        let _ = std::fs::write(
            dist.join("index.html"),
            "<!doctype html><title>Surratt Auto Inventory Manager</title><p>The web app isn't built. Run <code>npm run build</code>.</p>",
        );
    }
    println!("cargo:rerun-if-changed=../../dist/index.html");
}
