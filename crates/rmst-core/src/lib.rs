pub mod cache;
pub mod color;
pub mod ffi;
pub mod fingerprint;
pub mod grouper;
pub mod inpaint;
pub mod manga;
pub mod session;
pub mod similarity;
pub mod state;
pub mod types;

pub fn core_version() -> String {
    format!(
        "rmst-core {} ({}-{})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::ARCH,
        std::env::consts::OS
    )
}
