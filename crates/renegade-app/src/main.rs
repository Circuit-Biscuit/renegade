//! The plain executable: Renegade without CEF's sandbox, for development (`cargo run`). The
//! sandboxed form is CEF's bootstrap executable loading `renegade.dll` (D21).

fn main() -> anyhow::Result<()> {
    renegade_app::main(std::ptr::null_mut())
}
