// Embed the Windows application manifest with the MSVC linker. Without its Windows 10 entry
// Chromium sees Windows 8, the GPU process dies at start and everything renders in software
// (docs/spikes/S1-window-and-view.md). And Renegade's icon, a compiled resource the linker takes
// as it is (scripts/icon.py makes it from ui/logo.svg, D124).
fn main() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/renegade.exe.manifest");
    let icon = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packaging/windows/renegade.res"
    );
    println!("cargo::rerun-if-changed={manifest}");
    println!("cargo::rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo::rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo::rustc-link-arg-bins=/MANIFESTINPUT:{manifest}");
        println!("cargo::rustc-link-arg-bins={icon}");
    }
}
