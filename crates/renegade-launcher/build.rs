// Renegade's icon on the launcher, the renegade.exe that the installed shortcuts start: a
// compiled resource the MSVC linker takes as it is (scripts/icon.py makes it, D124).
fn main() {
    let icon = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packaging/windows/renegade.res"
    );
    println!("cargo::rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo::rustc-link-arg-bins={icon}");
    }
}
