fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_GUI").is_some() {
        println!("cargo:rerun-if-changed=../../desktop/dist");
    }
}
