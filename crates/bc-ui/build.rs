//! Gives the program its icon on Windows. GPUI looks for number 1.

use embed_resource::{CompilationResult, NONE, compile_for};

fn main() -> Result<(), CompilationResult> {
    println!("cargo::rerun-if-changed=assets/logo/icon.ico");
    println!("cargo::rerun-if-changed=assets/logo/windows.rc");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return Ok(());
    }
    compile_for("assets/logo/windows.rc", ["battlecruiser"], NONE).manifest_required()
}
