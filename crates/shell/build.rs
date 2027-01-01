//! Gives the program its icon, its manifest and what Explorer says about it.
fn main() {
    println!("cargo:rerun-if-changed=res");
    let mut r = winresource::WindowsResource::new();
    // 0.7.1+2 is 0.7.1.2, for Explorer as well.
    let version = env!("CARGO_PKG_VERSION").replace('+', ".");
    let number = version.split('.').fold(0, |n, p| n << 16 | p.parse::<u64>().unwrap_or(0));
    r.set_version_info(winresource::VersionInfo::FILEVERSION, number).set_version_info(winresource::VersionInfo::PRODUCTVERSION, number);
    r.set("FileVersion", &version).set("ProductVersion", &version);
    r.set_icon("res/smooth.ico")
        .set_manifest_file("res/smooth.manifest")
        .set("ProductName", "Smooth")
        .set("FileDescription", "Smooth")
        .set("CompanyName", "Smooth contributors")
        .set("OriginalFilename", "smooth.exe")
        .set("InternalName", "smooth")
        .set("LegalCopyright", "Smooth contributors, GPL-3.0");
    if let Err(e) = r.compile() {
        // The program works without it, for those who build without the resource compiler.
        println!("cargo:warning=no icon: {e}");
    }
}
