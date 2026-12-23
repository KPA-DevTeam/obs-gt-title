//! FFI bridge between Rust (`registry.rs`) and the Native Qt6 GT Controller dock (`src/dock/gt_dock.cpp`).

#![allow(clippy::missing_safety_doc)]

#[cfg(gt_qt_dock)]
use std::ffi::{CStr, CString, c_char, c_void};

#[cfg(gt_qt_dock)]
use obs_wrapper::obs_sys::{
    obs_data_create, obs_data_release, obs_data_set_string, obs_frontend_add_dock_by_id,
    obs_frontend_get_current_scene, obs_frontend_get_main_window, obs_frontend_remove_dock,
    obs_scene_add, obs_scene_from_source, obs_source_create, obs_source_release,
};

#[cfg(gt_qt_dock)]
use crate::registry;

#[cfg(gt_qt_dock)]
const DOCK_ID: &CStr = c"gt_title_controller";
#[cfg(gt_qt_dock)]
const DOCK_TITLE: &CStr = c"GT Controller";

#[cfg(gt_qt_dock)]
unsafe extern "C" {
    fn gt_dock_create(parent: *mut c_void) -> *mut c_void;
}

#[cfg(gt_qt_dock)]
pub fn register_dock() {
    unsafe {
        let parent = obs_frontend_get_main_window();
        if parent.is_null() {
            return;
        }
        let widget = gt_dock_create(parent);
        if widget.is_null() {
            log::error!("GT Title failed to create Qt6 GT Controller dock widget");
            return;
        }
        if !obs_frontend_add_dock_by_id(DOCK_ID.as_ptr(), DOCK_TITLE.as_ptr(), widget) {
            log::warn!("GT Title failed to register GT Controller dock with OBS frontend");
        }
    }
}

#[cfg(not(gt_qt_dock))]
pub fn register_dock() {
    log::info!("GT Title built without Qt6 headers; Native GT Controller dock is disabled");
}

#[cfg(gt_qt_dock)]
pub fn unregister_dock() {
    unsafe {
        obs_frontend_remove_dock(DOCK_ID.as_ptr());
    }
}

#[cfg(not(gt_qt_dock))]
pub fn unregister_dock() {}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_revision() -> u64 {
    registry::prune_removed();
    registry::revision()
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_snapshot_json() -> *mut c_char {
    let json = registry::snapshot_json();
    match CString::new(json) {
        Ok(cstr) => cstr.into_raw(),
        Err(_) => CString::new("[]").expect("valid json").into_raw(),
    }
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gt_bridge_free_string(ptr: *mut c_char) {
    if !ptr.is_null() {
        unsafe {
            let _ = CString::from_raw(ptr);
        }
    }
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_toggle_in_out(id: u64) {
    registry::toggle_in_out(id);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_play_in(id: u64) {
    registry::play_in(id);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_play_out(id: u64) {
    registry::play_out(id);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_play_storyboard(id: u64, index: usize) {
    registry::play_storyboard_index(id, index);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_set_channel(id: u64, channel: u8) {
    registry::set_channel(id, channel);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_reload(id: u64) {
    registry::reload(id);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub extern "C" fn gt_bridge_open_properties(id: u64) {
    registry::open_properties(id);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gt_bridge_edit_text(id: u64, key: *const c_char, text: *const c_char) {
    if key.is_null() || text.is_null() {
        return;
    }
    let key = unsafe { CStr::from_ptr(key) }.to_string_lossy();
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    registry::edit_field_text(id, &key, &text);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gt_bridge_set_countdown(
    id: u64,
    key: *const c_char,
    duration_secs: f64,
    format: *const c_char,
) {
    if key.is_null() {
        return;
    }
    let key = unsafe { CStr::from_ptr(key) }.to_string_lossy();
    let format = if format.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(format) }
            .to_string_lossy()
            .into_owned()
    };
    registry::set_countdown(id, &key, duration_secs, &format);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gt_bridge_control_countdown(id: u64, key: *const c_char, action: i32) {
    if key.is_null() {
        return;
    }
    let key = unsafe { CStr::from_ptr(key) }.to_string_lossy();
    registry::control_countdown(id, &key, action);
}

#[cfg(gt_qt_dock)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn gt_bridge_add_gtzip_source(path: *const c_char) {
    if path.is_null() {
        return;
    }
    let path_str = unsafe { CStr::from_ptr(path) }.to_string_lossy();
    if path_str.is_empty() {
        return;
    }
    let stem = std::path::Path::new(path_str.as_ref())
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("GT Title");
    let Ok(c_name) = CString::new(stem.replace('\0', "")) else {
        return;
    };
    let Ok(c_path) = CString::new(path_str.replace('\0', "")) else {
        return;
    };
    unsafe {
        let scene_src = obs_frontend_get_current_scene();
        if scene_src.is_null() {
            return;
        }
        let scene = obs_scene_from_source(scene_src);
        if !scene.is_null() {
            let settings = obs_data_create();
            obs_data_set_string(settings, c"file".as_ptr(), c_path.as_ptr());
            let source = obs_source_create(
                c"gt_title".as_ptr(),
                c_name.as_ptr(),
                settings,
                std::ptr::null_mut(),
            );
            obs_data_release(settings);
            if !source.is_null() {
                obs_scene_add(scene, source);
                obs_source_release(source);
            }
        }
        obs_source_release(scene_src);
    }
    registry::bump_revision();
}
