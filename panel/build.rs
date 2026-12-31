fn main() {
    println!("cargo:rerun-if-changed=../web/dist");
    if !std::path::Path::new("../web/dist/index.html").is_file() {
        panic!("请先运行 npm ci --prefix web && npm run build --prefix web");
    }
}
