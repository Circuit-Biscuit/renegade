// Renegade's icon (scripts/icon.py, D124) and a manifest that asks for no administrator rights:
// without one, Windows guesses that an .exe named "setup" wants them and asks (D170).
fn main() {
    let icon = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packaging/windows/renegade.res"
    );
    println!("cargo::rerun-if-changed={icon}");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo::rustc-link-arg-bins={icon}");
        println!("cargo::rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo::rustc-link-arg-bins=/MANIFESTUAC:level='asInvoker' uiAccess='false'");
    }
}
