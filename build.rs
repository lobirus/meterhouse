fn main() {
    // The console is built separately with npm. Without it, the program still works.
    std::fs::create_dir_all("web/dist").expect("web/dist can be created");
    println!("cargo:rerun-if-changed=web/dist");
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed=providers");
}
