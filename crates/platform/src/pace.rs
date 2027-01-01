//! How often the screen is drawn. One with a dynamic refresh rate rests at 60 Hz, and goes up to 120 Hz and more only while a
//! program asks for it. Any other screen keeps to the rate it is set to, and asking changes nothing.
use std::sync::OnceLock;
use windows::core::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type Boost = unsafe extern "system" fn(BOOL) -> HRESULT;

/// Windows 10 does not have it, and a program that names it outright would not even start there.
fn boost() -> Option<Boost> {
    static BOOST: OnceLock<Option<Boost>> = OnceLock::new();
    *BOOST.get_or_init(|| unsafe {
        let m = LoadLibraryExW(w!("dcomp.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let f = GetProcAddress(m, s!("DCompositionBoostCompositorClock"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Boost>(f))
    })
}

/// The screen is drawn as often as it can be for as long as this is there. Windows counts who asks, so each one is taken back once.
pub struct Fast(Boost);
impl Fast {
    pub fn ask() -> Option<Fast> {
        boost().filter(|f| unsafe { f(true.into()) }.is_ok()).map(Fast)
    }
}
impl Drop for Fast {
    fn drop(&mut self) {
        let _ = unsafe { (self.0)(false.into()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_can_be_asked_for_again_and_again() {
        for _ in 0..3 {
            assert_eq!(Fast::ask().is_some(), boost().is_some());
        }
    }
}
