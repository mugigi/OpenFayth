//! Loads the game code library (built once on this computer from the player's disc) and gives its functions to the
//! dispatch loop.

use game_abi::{Ctx, EntryPoint, GameCode, ABI_VERSION, SYMBOL};
use std::path::PathBuf;

/// `FFX_GAME_CODE`, else `libgame_code.so` / `game_code.dll` / `libgame_code.dylib` in the folder of the program.
fn library() -> PathBuf {
    if let Some(p) = std::env::var_os("FFX_GAME_CODE") { return p.into(); }
    let name = format!("{}game_code{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    // On Android the libraries of the application are found by their name alone.
    if cfg!(target_os = "android") { return name.into(); }
    crate::direct_start::folder().map_or_else(|| name.clone().into(), |folder| folder.join(&name))
}

/// Must succeed before the first `dispatch::call`.
pub fn load() -> Result<(), String> {
    let path = library();
    let fail = |why: String| format!("Game code library {}: {why}\nRun the installation again to rebuild it from your disc.", path.display());
    // SAFETY: the library is the one built for this program; it has no constructor, and it is never unloaded.
    unsafe {
        let library = libloading::Library::new(&path).map_err(|e| fail(format!("cannot be loaded ({e})")))?;
        let entry = *library.get::<EntryPoint>(SYMBOL.as_bytes()).map_err(|e| fail(format!("not a game code library ({e})")))?;
        std::mem::forget(library);
        let code: *const GameCode = entry();
        // Only the version is read before knowing that the rest has the same layout.
        let version = std::ptr::addr_of!((*code).abi_version).read();
        if version != ABI_VERSION {
            return Err(fail(format!("made for another version of the program (interface {version}, expected {ABI_VERSION})")));
        }
        let size = (*code).ctx_size as usize;
        if size != std::mem::size_of::<Ctx>() {
            return Err(fail(format!("built differently from the program (context of {size} bytes, expected {})", std::mem::size_of::<Ctx>())));
        }
        ffx_dispatch::dispatch::install(&*code);
    }
    Ok(())
}
