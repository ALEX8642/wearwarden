fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("WearWarden.Shots"))
            .expect("embed manifest");
    }
    println!("cargo:rustc-env=WEARWARDEN_BUILD=a1b2c3d");
}
