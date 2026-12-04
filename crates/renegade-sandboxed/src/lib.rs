//! `renegade.dll`: the app's sandboxed entry point, exported for CEF's bootstrap executable. The
//! code lives in `renegade-app`; this crate only gives the DLL its name and the `sandbox` feature.

pub use renegade_app::RunWinMain;
