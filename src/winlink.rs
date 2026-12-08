//! Windows shortcuts (.lnk) written through Windows' own shell interfaces, including
//! the app ID (System.AppUserModel.ID) that Windows needs before it will show
//! pop-up notifications under HomeNet Watch's own name.

use std::ffi::c_void;
use std::path::Path;
use windows_sys::core::GUID;
use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};

type Hr = i32;
type This = *mut c_void;

const CLSID_SHELL_LINK: GUID = GUID::from_u128(0x00021401_0000_0000_c000_000000000046);
const IID_SHELL_LINK_W: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const IID_PERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);
const IID_PROPERTY_STORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}
const PKEY_APP_USER_MODEL_ID: PropertyKey = PropertyKey { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };

/// PROPVARIANT holding a wide string (VT_LPWSTR = 31).
#[repr(C)]
struct PropVariant {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    val: *mut u16,
    pad: usize,
}

#[repr(C)]
struct Unknown {
    query_interface: unsafe extern "system" fn(This, *const GUID, *mut This) -> Hr,
    add_ref: unsafe extern "system" fn(This) -> u32,
    release: unsafe extern "system" fn(This) -> u32,
}

#[repr(C)]
struct ShellLinkW {
    base: Unknown,
    get_path: usize,
    get_id_list: usize,
    set_id_list: usize,
    get_description: usize,
    set_description: unsafe extern "system" fn(This, *const u16) -> Hr,
    get_working_directory: usize,
    set_working_directory: unsafe extern "system" fn(This, *const u16) -> Hr,
    get_arguments: usize,
    set_arguments: unsafe extern "system" fn(This, *const u16) -> Hr,
    get_hotkey: usize,
    set_hotkey: usize,
    get_show_cmd: usize,
    set_show_cmd: usize,
    get_icon_location: usize,
    set_icon_location: unsafe extern "system" fn(This, *const u16, i32) -> Hr,
    set_relative_path: usize,
    resolve: usize,
    set_path: unsafe extern "system" fn(This, *const u16) -> Hr,
}

#[repr(C)]
struct PersistFile {
    base: Unknown,
    get_class_id: usize,
    is_dirty: usize,
    load: unsafe extern "system" fn(This, *const u16, u32) -> Hr,
    save: unsafe extern "system" fn(This, *const u16, i32) -> Hr,
    save_completed: usize,
    get_cur_file: usize,
}

#[repr(C)]
struct PropertyStore {
    base: Unknown,
    get_count: usize,
    get_at: usize,
    get_value: unsafe extern "system" fn(This, *const PropertyKey, *mut PropVariant) -> Hr,
    set_value: unsafe extern "system" fn(This, *const PropertyKey, *const PropVariant) -> Hr,
    commit: unsafe extern "system" fn(This) -> Hr,
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A COM object pointer that's released when dropped.
struct Com(This);
impl Com {
    unsafe fn vtbl<T>(&self) -> &T {
        &**(self.0 as *mut *const T)
    }
    unsafe fn query(&self, iid: &GUID) -> Result<Com, String> {
        let mut out: This = std::ptr::null_mut();
        let hr = (self.vtbl::<Unknown>().query_interface)(self.0, iid, &mut out);
        if hr < 0 || out.is_null() {
            return Err(format!("Windows refused (0x{:08x})", hr));
        }
        Ok(Com(out))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            (self.vtbl::<Unknown>().release)(self.0);
        }
    }
}

fn check(hr: Hr, what: &str) -> Result<(), String> {
    if hr < 0 {
        Err(format!("{} failed (0x{:08x})", what, hr))
    } else {
        Ok(())
    }
}

/// Run shell work on its own thread with COM set up (the window's thread has its own COM settings).
fn with_com<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    std::thread::spawn(move || unsafe {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let r = f();
        if hr >= 0 {
            CoUninitialize();
        }
        r
    })
    .join()
    .map_err(|_| "the shortcut helper stopped unexpectedly".to_string())?
}

unsafe fn new_link() -> Result<Com, String> {
    let mut p: This = std::ptr::null_mut();
    check(CoCreateInstance(&CLSID_SHELL_LINK, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_SHELL_LINK_W, &mut p), "Creating a shortcut")?;
    Ok(Com(p))
}

/// Write `lnk` pointing at `target`, with an icon, a description and the app ID.
pub fn write(lnk: &Path, target: &str, dir: &str, icon: &str, description: &str, app_id: &str) -> Result<(), String> {
    let (lnk, target, dir, icon, description, app_id) = (w(&lnk.to_string_lossy()), w(target), w(dir), w(icon), w(description), w(app_id));
    with_com(move || unsafe {
        let link = new_link()?;
        let v = link.vtbl::<ShellLinkW>();
        check((v.set_path)(link.0, target.as_ptr()), "Setting the program")?;
        check((v.set_working_directory)(link.0, dir.as_ptr()), "Setting the folder")?;
        check((v.set_arguments)(link.0, w("").as_ptr()), "Setting the arguments")?;
        check((v.set_description)(link.0, description.as_ptr()), "Setting the description")?;
        if icon.len() > 1 {
            check((v.set_icon_location)(link.0, icon.as_ptr(), 0), "Setting the icon")?;
        }
        let store = link.query(&IID_PROPERTY_STORE)?;
        let ps = store.vtbl::<PropertyStore>();
        let mut id = app_id.clone();
        let pv = PropVariant { vt: 31, r1: 0, r2: 0, r3: 0, val: id.as_mut_ptr(), pad: 0 };
        check((ps.set_value)(store.0, &PKEY_APP_USER_MODEL_ID, &pv), "Setting the app ID")?;
        check((ps.commit)(store.0), "Saving the app ID")?;
        let file = link.query(&IID_PERSIST_FILE)?;
        check((file.vtbl::<PersistFile>().save)(file.0, lnk.as_ptr(), 1), "Saving the shortcut")?;
        Ok(())
    })
}

/// The app ID stored in a shortcut, if any.
pub fn read_app_id(lnk: &Path) -> Option<String> {
    if !lnk.exists() {
        return None;
    }
    let lnk = w(&lnk.to_string_lossy());
    with_com(move || unsafe {
        let link = new_link()?;
        let file = link.query(&IID_PERSIST_FILE)?;
        check((file.vtbl::<PersistFile>().load)(file.0, lnk.as_ptr(), 0), "Reading the shortcut")?;
        let store = link.query(&IID_PROPERTY_STORE)?;
        let mut pv = PropVariant { vt: 0, r1: 0, r2: 0, r3: 0, val: std::ptr::null_mut(), pad: 0 };
        check((store.vtbl::<PropertyStore>().get_value)(store.0, &PKEY_APP_USER_MODEL_ID, &mut pv), "Reading the app ID")?;
        if pv.vt != 31 || pv.val.is_null() {
            return Ok(None);
        }
        let mut n = 0;
        while *pv.val.add(n) != 0 && n < 512 {
            n += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(pv.val, n));
        CoTaskMemFree(pv.val as *const c_void);
        Ok(Some(s))
    })
    .ok()
    .flatten()
}

/// Group this program's windows and pop-ups under the same ID as its shortcut.
pub fn set_process_app_id(app_id: &str) {
    let id = w(app_id);
    unsafe {
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_and_reads_a_shortcut_with_an_app_id() {
        let dir = std::env::temp_dir().join(format!("hnw-link-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lnk = dir.join("Test.lnk");
        let me = std::env::current_exe().unwrap().to_string_lossy().to_string();
        super::write(&lnk, &me, &dir.to_string_lossy(), "", "test", "DDID.HomeNetWatch.Test").unwrap();
        assert!(lnk.exists());
        assert_eq!(super::read_app_id(&lnk).as_deref(), Some("DDID.HomeNetWatch.Test"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
