use eldenring::cs::CSMenuManImp;
use fromsoftware_shared::FromStatic;
use std::time::Duration;
use windows::core::s;
use windows::Win32::System::LibraryLoader::GetModuleHandleA;

pub fn is_seamless_coop_active() -> bool {
    unsafe {
        // The second one is the name used by old versions
        GetModuleHandleA(s!("ersc.dll")).is_ok() || GetModuleHandleA(s!("elden_ring_seamless_coop.dll")).is_ok()
    }
}

pub fn await_seamless() {
    while unsafe { CSMenuManImp::instance() }.is_err() {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{copy, create_dir_all, remove_dir_all};
    use std::path::{Path, PathBuf};
    use windows::core::HSTRING;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::LoadLibraryW;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("spellwheel-{}-seamless", std::process::id()));
            create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = remove_dir_all(&self.0);
        }
    }

    // Loaded modules are visible to the whole test process, so this must be the only test that looks at them
    #[test]
    fn detects_both_dll_names() {
        // Any DLL works, since only the name matters
        let system_root = std::env::var_os("SystemRoot").unwrap();
        let any_dll = Path::new(&system_root).join("System32").join("version.dll");
        let dir = TempDir::new();

        assert!(!is_seamless_coop_active());
        for name in ["ersc.dll", "elden_ring_seamless_coop.dll"] {
            let path = dir.0.join(name);
            copy(&any_dll, &path).unwrap();

            // Unload it before asserting anything, because a loaded DLL can't be deleted
            let module = unsafe { LoadLibraryW(&HSTRING::from(path.as_path())) }.unwrap();
            let is_active = is_seamless_coop_active();
            unsafe { FreeLibrary(module) }.unwrap();

            assert!(is_active, "{name} wasn't detected");
            assert!(!is_seamless_coop_active(), "{name} is still detected after unloading it");
        }
    }
}
