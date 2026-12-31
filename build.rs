//! Links the Blood core, which scripts/build-core.sh leaves in core/out/<target>, and gives the program
//! its icons.

use std::path::Path;

fn main() {
    let target = std::env::var("TARGET").unwrap();
    let dir = Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("core/out").join(&target);
    let windows = target.contains("windows");
    let lib = dir.join(if windows { "clept_core.lib" } else { "libclept_core.a" });
    println!("cargo:rerun-if-changed={}", lib.display());
    assert!(lib.exists(), "{} is missing: run scripts/build-core.sh first", lib.display());
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=clept_core");
    if windows {
        // What Blood itself passes when it links for Windows.
        for lib in ["synchronization", "bcrypt", "ws2_32", "legacy_stdio_definitions"] {
            println!("cargo:rustc-link-lib={lib}");
        }
        println!("cargo:rerun-if-changed=assets/icon.ico");
        println!("cargo:rerun-if-changed=assets.rc");
        println!("cargo:rerun-if-changed=assets/clept.manifest");
        println!("cargo:rerun-if-changed=assets/tray.ico");
        // For the programs only, as each build of a library or a test would carry them too.
        embed_resource::compile_for("assets.rc", ["clept"], embed_resource::NONE).manifest_optional().unwrap();
    }
}
