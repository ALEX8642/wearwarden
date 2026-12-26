//! The icon and version that Explorer, Task Manager and code signing look at.
fn main() {
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("../../assets/icon.ico")
        .set("ProductName", "WearWarden")
        .set("FileDescription", "WearWarden service")
        .compile()
        .expect("icon");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
}
