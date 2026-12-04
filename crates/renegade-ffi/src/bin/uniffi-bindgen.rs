//! UniFFI's binding generator, built from the same UniFFI version as the library (the two must
//! match): `cargo run -p renegade-ffi --features bindgen --bin uniffi-bindgen -- generate
//! --library target/debug/renegade_ffi.dll --language kotlin --out-dir target/kotlin`.
fn main() {
    uniffi::uniffi_bindgen_main()
}
