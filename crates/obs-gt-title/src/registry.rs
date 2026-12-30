//! Global registry of active GT Title sources, overlay channel coordination,
//! page switching, and quick text/countdown controls shared by hotkeys and the Qt6 dock.

#![allow(dead_code)]

use std::ffi::CStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use gt_native_renderer::Session;
use obs_wrapper::obs_sys::{
    self, obs_data_release, obs_data_set_bool, obs_data_set_int, obs_data_set_string,
    obs_frontend_open_source_properties, obs_source_get_name, obs_source_get_settings,
    obs_source_removed, obs_source_update_properties,
};

use crate::{LoadRequest, OnAirState, SourceState, lock, setting_key_cstr};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static REVISION: AtomicU64 = AtomicU64::new(1);

static REGISTRY: Mutex<Vec<RegisteredSource>> = Mutex::new(Vec::new());

struct RegisteredSource {
    id: u64,
    state: Arc<Mutex<SourceState>>,
    requests: Sender<LoadRequest>,
    source_ptr: usize,
    channel: u8,
    active: bool,
}

fn persist_on_air(source_ptr: usize, on_air: bool) {
    if source_ptr == 0 {
        return;
    }
    unsafe {
        let ptr = source_ptr as *mut obs_sys::obs_source_t;
        let settings = obs_source_get_settings(ptr);
        if !settings.is_null() {
            obs_data_set_bool(settings, c"on_air".as_ptr(), on_air);
            obs_data_release(settings);
        }
    }
}

pub fn bump_revision() {
    REVISION.fetch_add(1, Ordering::Relaxed);
}

pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// Scans registered sources and removes any that OBS has marked as removed/deleted
/// (e.g., while still briefly held in OBS's undo buffer) and drops their cached
/// renderer session immediately.
pub fn prune_removed() {
    let mut removed_states = Vec::new();
    {
        let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let before = reg.len();
        reg.retain(|entry| {
            let is_removed = entry.source_ptr == 0
                || unsafe { obs_source_removed(entry.source_ptr as *const obs_sys::obs_source_t) };
            if is_removed {
                removed_states.push(Arc::clone(&entry.state));
            }
            !is_removed
        });
        if reg.len() != before {
            bump_revision();
        }
    }
    for state_arc in removed_states {
        let mut state = lock(&state_arc);
        state.session = None;
    }
}

pub fn register(
    state: Arc<Mutex<SourceState>>,
    requests: Sender<LoadRequest>,
    source_ptr: *mut obs_sys::obs_source_t,
    channel: u8,
    active: bool,
) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
    reg.push(RegisteredSource {
        id,
        state,
        requests,
        source_ptr: source_ptr as usize,
        channel: channel.min(4),
        active,
    });
    bump_revision();
    id
}

pub fn unregister(id: u64) {
    let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
    reg.retain(|entry| entry.id != id);
    bump_revision();
}

pub fn sync_channel(id: u64, channel: u8) {
    let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = reg.iter_mut().find(|entry| entry.id == id) {
        let clamped = channel.min(4);
        if entry.channel != clamped {
            entry.channel = clamped;
            bump_revision();
        }
    }
}

pub fn set_channel(id: u64, channel: u8) {
    let clamped = channel.min(4);
    let source_ptr = {
        let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        entry.channel = clamped;
        entry.source_ptr
    };
    if source_ptr != 0 {
        unsafe {
            let ptr = source_ptr as *mut obs_sys::obs_source_t;
            let settings = obs_source_get_settings(ptr);
            if !settings.is_null() {
                obs_data_set_int(settings, c"overlay_channel".as_ptr(), i64::from(clamped));
                obs_data_release(settings);
            }
        }
    }
    bump_revision();
}

pub fn set_active(id: u64, active: bool) {
    let source_ptr = {
        let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        let changed = entry.active != active;
        entry.active = active;
        if changed {
            bump_revision();
        }
        entry.source_ptr
    };
    persist_on_air(source_ptr, active);
}

pub fn play_in(id: u64) {
    let (target_state, target_ptr, to_out) = {
        let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(pos) = reg.iter().position(|e| e.id == id) else {
            return;
        };
        let channel = reg[pos].channel;
        reg[pos].active = true;
        let target_state = Arc::clone(&reg[pos].state);
        let target_ptr = reg[pos].source_ptr;
        let mut others = Vec::new();
        if channel > 0 {
            for entry in reg.iter_mut() {
                if entry.id != id && entry.channel == channel && entry.active {
                    entry.active = false;
                    others.push((Arc::clone(&entry.state), entry.source_ptr));
                }
            }
        }
        (target_state, target_ptr, others)
    };
    for (other, other_ptr) in to_out {
        let mut state = lock(&other);
        if state.on_air != OnAirState::Off {
            state.on_air = OnAirState::TransitioningOut;
        }
        if let Some(session) = state.session.as_mut() {
            session.play_out();
        }
        drop(state);
        persist_on_air(other_ptr, false);
    }
    {
        let mut state = lock(&target_state);
        state.on_air = OnAirState::On;
        if let Some(session) = state.session.as_mut() {
            session.play_in();
        }
    }
    persist_on_air(target_ptr, true);
    bump_revision();
}

pub fn play_out(id: u64) {
    let (target_state, target_ptr) = {
        let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter_mut().find(|e| e.id == id) else {
            return;
        };
        entry.active = false;
        (Arc::clone(&entry.state), entry.source_ptr)
    };
    {
        let mut state = lock(&target_state);
        if state.on_air != OnAirState::Off {
            state.on_air = OnAirState::TransitioningOut;
            if let Some(session) = state.session.as_mut() {
                session.play_out();
            }
        }
    }
    persist_on_air(target_ptr, false);
    bump_revision();
}

pub fn toggle_in_out(id: u64) {
    let is_active = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        reg.iter().find(|e| e.id == id).is_some_and(|e| e.active)
    };
    if is_active {
        play_out(id);
    } else {
        play_in(id);
    }
}

pub fn play_storyboard_index(id: u64, index: usize) {
    let (target_state, source_ptr, to_out) = {
        let mut reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(pos) = reg.iter().position(|e| e.id == id) else {
            return;
        };
        let channel = reg[pos].channel;
        reg[pos].active = true;
        let target_state = Arc::clone(&reg[pos].state);
        let source_ptr = reg[pos].source_ptr;
        let mut others = Vec::new();
        if channel > 0 {
            for entry in reg.iter_mut() {
                if entry.id != id && entry.channel == channel && entry.active {
                    entry.active = false;
                    others.push((Arc::clone(&entry.state), entry.source_ptr));
                }
            }
        }
        (target_state, source_ptr, others)
    };
    for (other, other_ptr) in to_out {
        let mut state = lock(&other);
        if state.on_air != OnAirState::Off {
            state.on_air = OnAirState::TransitioningOut;
        }
        if let Some(session) = state.session.as_mut() {
            session.play_out();
        }
        drop(state);
        persist_on_air(other_ptr, false);
    }
    persist_on_air(source_ptr, true);
    let board_id = {
        let mut state = lock(&target_state);
        state.on_air = OnAirState::On;
        let Some(session) = state.session.as_mut() else {
            return;
        };
        let Some(board) = session.storyboards().get(index) else {
            return;
        };
        let board_id = board.id.clone();
        session.play_storyboard(index);
        state.storyboard = board_id.clone();
        board_id
    };
    if source_ptr != 0 {
        unsafe {
            let ptr = source_ptr as *mut obs_sys::obs_source_t;
            let settings = obs_source_get_settings(ptr);
            if !settings.is_null() {
                if let Ok(c_id) = std::ffi::CString::new(board_id) {
                    obs_data_set_string(settings, c"storyboard".as_ptr(), c_id.as_ptr());
                }
                obs_data_release(settings);
            }
            obs_source_update_properties(ptr);
        }
    }
    bump_revision();
}

pub fn play_page_number(id: u64, page_one_based: usize) {
    if page_one_based == 0 {
        return;
    }
    let index = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter().find(|e| e.id == id) else {
            return;
        };
        let state = lock(&entry.state);
        let Some(session) = state.session.as_ref() else {
            return;
        };
        page_indices(session).get(page_one_based - 1).copied()
    };
    if let Some(index) = index {
        play_storyboard_index(id, index);
    }
}

pub fn step_page(id: u64, delta: isize) {
    let next_index = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter().find(|e| e.id == id) else {
            return;
        };
        let state = lock(&entry.state);
        let Some(session) = state.session.as_ref() else {
            return;
        };
        let pages = page_indices(session);
        if pages.is_empty() {
            return;
        }
        let current = session
            .selected_storyboard()
            .and_then(|sel| pages.iter().position(|&idx| idx == sel))
            .unwrap_or(0);
        let len = pages.len() as isize;
        let next_pos = (current as isize + delta).rem_euclid(len) as usize;
        pages[next_pos]
    };
    play_storyboard_index(id, next_index);
}

fn page_indices(session: &Session) -> Vec<usize> {
    let explicit: Vec<usize> = session
        .storyboards()
        .iter()
        .enumerate()
        .filter(|(_, board)| {
            board
                .label
                .get(..4)
                .is_some_and(|p| p.eq_ignore_ascii_case("page"))
        })
        .map(|(idx, _)| idx)
        .collect();
    if !explicit.is_empty() {
        explicit
    } else {
        (0..session.storyboards().len()).collect()
    }
}

pub fn reload(id: u64) {
    let (target_state, requests) = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter().find(|e| e.id == id) else {
            return;
        };
        (Arc::clone(&entry.state), entry.requests.clone())
    };
    let mut state = lock(&target_state);
    if state.path.is_empty() {
        return;
    }
    state.generation = state.generation.wrapping_add(1);
    let generation = state.generation;
    let path = state.path.clone();
    drop(state);
    let _ = requests.send(LoadRequest {
        generation,
        path,
        reset_to_defaults: false,
    });
}

pub fn open_properties(id: u64) {
    let source_ptr = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        reg.iter()
            .find(|e| e.id == id)
            .map(|e| e.source_ptr)
            .unwrap_or(0)
    };
    if source_ptr != 0 {
        unsafe { obs_frontend_open_source_properties(source_ptr as *mut obs_sys::obs_source_t) }
    }
}

pub fn edit_field_text(id: u64, key: &str, text: &str) {
    let (target_state, source_ptr) = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter().find(|e| e.id == id) else {
            return;
        };
        (Arc::clone(&entry.state), entry.source_ptr)
    };
    {
        let mut state = lock(&target_state);
        if let Some(session) = state.session.as_mut() {
            session.edit_text(key, text);
        }
    }
    if source_ptr != 0 {
        unsafe {
            let ptr = source_ptr as *mut obs_sys::obs_source_t;
            let settings = obs_source_get_settings(ptr);
            if !settings.is_null() {
                if let (Some(c_key), Ok(c_val)) = (
                    setting_key_cstr("text", key),
                    std::ffi::CString::new(text.replace('\0', "")),
                ) {
                    obs_data_set_string(settings, c_key.as_ptr(), c_val.as_ptr());
                }
                obs_data_release(settings);
            }
        }
    }
    bump_revision();
}

pub fn set_countdown(id: u64, key: &str, duration_secs: f64, format: &str) {
    let target_state = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter().find(|e| e.id == id) else {
            return;
        };
        Arc::clone(&entry.state)
    };
    let mut state = lock(&target_state);
    if let Some(session) = state.session.as_mut() {
        let fmt = if format.trim().is_empty() {
            None
        } else {
            Some(format)
        };
        session.set_countdown(key, duration_secs, fmt);
    }
    bump_revision();
}

pub fn control_countdown(id: u64, key: &str, action: i32) {
    let target_state = {
        let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
        let Some(entry) = reg.iter().find(|e| e.id == id) else {
            return;
        };
        Arc::clone(&entry.state)
    };
    let mut state = lock(&target_state);
    if let Some(session) = state.session.as_mut() {
        match action {
            1 => {
                session.start_countdown(key);
            }
            2 => {
                session.pause_countdown(key);
            }
            _ => {
                session.reset_countdown(key);
            }
        }
    }
    bump_revision();
}

/// Serializes all registered GT Title sources as JSON for the Qt6 dock.
pub fn snapshot_json() -> String {
    let reg = REGISTRY.lock().unwrap_or_else(|p| p.into_inner());
    let mut out = String::from("[");
    for (i, entry) in reg.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let name = if entry.source_ptr != 0 {
            unsafe {
                let ptr = obs_source_get_name(entry.source_ptr as *const obs_sys::obs_source_t);
                if ptr.is_null() {
                    String::from("GT Title")
                } else {
                    CStr::from_ptr(ptr).to_string_lossy().into_owned()
                }
            }
        } else {
            String::from("GT Title")
        };
        let state = lock(&entry.state);
        out.push_str(&format!(
            "{{\"id\":{},\"name\":{},\"file\":{},\"channel\":{},\"active\":{},\"storyboards\":[",
            entry.id,
            json_escape(&name),
            json_escape(&state.path),
            entry.channel,
            entry.active
        ));
        if let Some(session) = state.session.as_ref() {
            let selected = session.selected_storyboard();
            for (idx, board) in session.storyboards().iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&format!(
                    "{{\"index\":{},\"id\":{},\"label\":{},\"selected\":{}}}",
                    idx,
                    json_escape(&board.id),
                    json_escape(&board.label),
                    selected == Some(idx)
                ));
            }
            out.push_str("],\"fields\":[");
            for (fidx, field) in session.fields().iter().enumerate() {
                if fidx > 0 {
                    out.push(',');
                }
                out.push_str(&format!(
                    "{{\"key\":{},\"name\":{},\"text\":{}}}",
                    json_escape(&field.key),
                    json_escape(&field.name),
                    json_escape(&field.text)
                ));
            }
        } else {
            out.push_str("],\"fields\":[");
        }
        out.push_str("]}");
    }
    out.push(']');
    out
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
