//! The plain (unsandboxed) executable. Everything lives in the library so that the same code
//! can also be built as the DLL that CEF's sandbox bootstrap loads: see `RunConsoleMain`.

fn main() {
    renegade_spikes_lib::run(std::ptr::null_mut());
}
