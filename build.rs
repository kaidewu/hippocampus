use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=src/storage/sqlite/migrations");
    println!("cargo:rerun-if-changed=src/storage/postgres/migrations");
    println!("cargo:rerun-if-env-changed=HIPPOCAMPUS_REQUIRE_WEB");
    let dist = Path::new("web/dist");
    // ponytail: creates the gitignored dir outside OUT_DIR so a missing UI does not force a rebuild on every cargo run
    let _ = std::fs::create_dir_all(dist);
    println!("cargo:rerun-if-changed=web/dist");
    if !dist.join("index.html").is_file() {
        if std::env::var_os("HIPPOCAMPUS_REQUIRE_WEB").is_some_and(|v| v == "1") {
            panic!(
                "web/dist/index.html missing and HIPPOCAMPUS_REQUIRE_WEB=1: run `pnpm -C web build` first"
            );
        }
        println!(
            "cargo:warning=web/dist/index.html missing: web UI not embedded (run `pnpm -C web build`, then rebuild)"
        );
    }
}
