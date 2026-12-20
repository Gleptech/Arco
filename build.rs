fn main() {
    println!("cargo:rerun-if-changed=assets/arco.ico");
    println!("cargo:rerun-if-changed=Cargo.toml");

    let mut res = winres::WindowsResource::new();

    res.set_icon("assets/arco.ico");
    res.set("ProductName", "Arco");
    res.set("FileDescription", "Arco - Ambient Desktop Utility");
    res.set("CompanyName", "Gleptech");
    res.set("LegalCopyright", "Copyright (c) 2026 Gleptech");
    res.set("OriginalFilename", "arco.exe");
    res.set("InternalName", "Arco");
    res.set("ProductVersion", env!("CARGO_PKG_VERSION"));
    res.set("FileVersion", env!("CARGO_PKG_VERSION"));

    res.compile().expect("Could not embed Arco resources");
}
