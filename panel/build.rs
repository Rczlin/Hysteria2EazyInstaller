fn main() {
    println!("cargo:rerun-if-changed=../web/dist");
    println!("cargo:rerun-if-changed=../Hy2Installer.sh");
    if !std::path::Path::new("../web/dist/index.html").is_file() {
        panic!("请先运行 npm ci --prefix web && npm run build --prefix web");
    }
}
