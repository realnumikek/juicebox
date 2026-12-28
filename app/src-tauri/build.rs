use std::{env, fs, path::Path};

fn main() {
    // The server this copy of the app is made for, so that nobody has to paste a link. It stays out of
    // the repository: put the link into `juicebox.link` next to the main Cargo.toml.
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../juicebox.link");
    println!("cargo:rerun-if-changed={}", file.display());
    println!("cargo:rerun-if-env-changed=JUICEBOX_SERVER");
    let link = env::var("JUICEBOX_SERVER").or_else(|_| fs::read_to_string(file)).unwrap_or_default();
    println!("cargo:rustc-env=JUICEBOX_HOME={}", link.trim());
    tauri_build::build()
}
