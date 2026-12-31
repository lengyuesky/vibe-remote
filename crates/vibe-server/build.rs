fn main() {
    println!("cargo:rerun-if-changed=../../web/dist");
    println!("cargo:rerun-if-changed=../../web/index.html");
    println!("cargo:rustc-check-cfg=cfg(web_built)");
    if std::path::Path::new("../../web/dist/index.html").exists() {
        println!("cargo:rustc-cfg=web_built");
    } else {
        println!("cargo:warning=先构建网页以嵌入静态资源，参见 README");
    }
}
