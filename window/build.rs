//! Gives the program its icon.

fn main() {
    println!("cargo:rerun-if-changed=../assets.rc");
    println!("cargo:rerun-if-changed=../assets/clept.manifest");
    println!("cargo:rerun-if-changed=../assets/icon.ico");
    embed_resource::compile("../assets.rc", embed_resource::NONE).manifest_optional().unwrap();
}
