//! OBS Studio input source that composites GT titles on the GPU.
//!
//! File loading runs on a worker thread. Raster uploads and draws stay on the
//! graphics thread, which is where OBS requires texture lifetime to be managed.

mod dock;
mod registry;

use std::ffi::{CStr, CString, c_void};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use gt_native_renderer::{
    Blend, DrawSprite, FontChoice, Raster, Session, StoryKind, Transport, setting_key,
};
use obs_wrapper::graphics::{GraphicsColorFormat, GraphicsTexture};
use obs_wrapper::log::Logger;
use obs_wrapper::media::state::MediaState;
use obs_wrapper::obs_string;
use obs_wrapper::obs_sys::{
    self, OBS_FONT_BOLD, OBS_FONT_ITALIC, OBS_FONT_STRIKEOUT, OBS_FONT_UNDERLINE,
    OBS_SOURCE_CUSTOM_DRAW, bfree, gs_blend_function, gs_blend_type_GS_BLEND_INVSRCALPHA,
    gs_blend_type_GS_BLEND_ONE, gs_blend_type_GS_BLEND_ZERO, gs_draw_sprite_subregion,
    gs_effect_create, gs_effect_destroy, gs_effect_get_param_by_name, gs_effect_loop,
    gs_effect_set_texture, gs_effect_set_vec4, gs_matrix_pop, gs_matrix_push, gs_matrix_rotaa4f,
    gs_matrix_scale3f, gs_matrix_translate3f, gs_reset_blend_state, obs_data_erase,
    obs_data_set_obj, obs_enter_graphics, obs_get_locale, obs_hotkey_register_source,
    obs_hotkey_unregister, obs_leave_graphics, obs_source_get_settings,
    obs_source_update_properties,
};
use obs_wrapper::prelude::*;
use obs_wrapper::properties::{
    BoolProp, FontProp, PathProp, PathType, Properties, TextProp, TextType,
};
use obs_wrapper::source::*;
use obs_wrapper::wrapper::PtrWrapper;

const EFFECT: &str = r#"
uniform float4x4 ViewProj;
uniform texture2d image;
uniform texture2d mask_image;
uniform float4 color;
uniform float4 sprite_size;
uniform float4 xform_pos;
uniform float4 xform_rs;
uniform float4 mask_rect;
uniform float4 clip_rect;

sampler_state def_sampler {
    Filter   = Linear;
    AddressU = Clamp;
    AddressV = Clamp;
};

struct VertData {
    float4 pos : POSITION;
    float2 uv  : TEXCOORD0;
};

struct FragData {
    float4 pos        : POSITION;
    float2 uv         : TEXCOORD0;
    float2 canvas_pos : TEXCOORD1;
};

FragData VSDefault(VertData vert_in)
{
    FragData vert_out;
    vert_out.pos = mul(float4(vert_in.pos.xyz, 1.0), ViewProj);
    vert_out.uv  = vert_in.uv;
    float2 p = vert_in.pos.xy * sprite_size.xy + xform_pos.xy;
    p *= xform_rs.zw;
    float2 r = float2(
        p.x * xform_rs.x - p.y * xform_rs.y,
        p.x * xform_rs.y + p.y * xform_rs.x
    );
    vert_out.canvas_pos = r + xform_pos.zw;
    return vert_out;
}

float4 PSDraw(FragData vert_in) : TARGET
{
    if (vert_in.canvas_pos.x < clip_rect.x || vert_in.canvas_pos.y < clip_rect.y ||
        vert_in.canvas_pos.x > clip_rect.z || vert_in.canvas_pos.y > clip_rect.w) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    return image.Sample(def_sampler, vert_in.uv) * color;
}

float4 PSDrawMasked(FragData vert_in) : TARGET
{
    if (vert_in.canvas_pos.x < clip_rect.x || vert_in.canvas_pos.y < clip_rect.y ||
        vert_in.canvas_pos.x > clip_rect.z || vert_in.canvas_pos.y > clip_rect.w) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    float2 mask_uv = (vert_in.canvas_pos - mask_rect.xy) * mask_rect.zw;
    float mask_a = 0.0;
    if (mask_uv.x >= 0.0 && mask_uv.y >= 0.0 && mask_uv.x <= 1.0 && mask_uv.y <= 1.0) {
        mask_a = mask_image.Sample(def_sampler, mask_uv).a;
    }
    return image.Sample(def_sampler, vert_in.uv) * color * mask_a;
}

technique Draw
{
    pass
    {
        vertex_shader = VSDefault(vert_in);
        pixel_shader  = PSDraw(vert_in);
    }
}

technique DrawMasked
{
    pass
    {
        vertex_shader = VSDefault(vert_in);
        pixel_shader  = PSDrawMasked(vert_in);
    }
}
"#;

struct GtTitleModule {
    context: ModuleRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnAirState {
    Off,
    On,
    TransitioningOut,
}

pub(crate) struct SourceState {
    pub(crate) session: Option<Session>,
    pub(crate) path: String,
    pub(crate) generation: u64,
    pub(crate) storyboard: String,
    pub(crate) on_air: OnAirState,
}

pub(crate) struct LoadRequest {
    pub(crate) generation: u64,
    pub(crate) path: String,
    pub(crate) reset_to_defaults: bool,
}

enum LoadResult {
    Ready {
        generation: u64,
        session: Box<Session>,
        reset_to_defaults: bool,
    },
    Failed {
        generation: u64,
        path: String,
        message: String,
    },
}

struct GpuSprite {
    id: String,
    revision: u64,
    texture: GraphicsTexture,
}

enum HotkeyAction {
    TransitionIn(u64),
    TransitionOut(u64),
    NextPage(u64),
    PrevPage(u64),
    Page(u64, usize),
}

struct HotkeyBinding {
    id: obs_sys::obs_hotkey_id,
    data: *mut HotkeyAction,
}

unsafe extern "C" fn hotkey_callback(
    data: *mut c_void,
    _id: obs_sys::obs_hotkey_id,
    _hotkey: *mut obs_sys::obs_hotkey_t,
    pressed: bool,
) {
    if !pressed || data.is_null() {
        return;
    }
    let action = unsafe { &*(data as *const HotkeyAction) };
    match *action {
        HotkeyAction::TransitionIn(reg_id) => registry::play_in(reg_id),
        HotkeyAction::TransitionOut(reg_id) => registry::play_out(reg_id),
        HotkeyAction::NextPage(reg_id) => registry::step_page(reg_id, 1),
        HotkeyAction::PrevPage(reg_id) => registry::step_page(reg_id, -1),
        HotkeyAction::Page(reg_id, page) => registry::play_page_number(reg_id, page),
    }
}

fn bind_hotkey(
    source_ptr: *mut obs_sys::obs_source_t,
    name: &str,
    description: &str,
    action: HotkeyAction,
) -> Option<HotkeyBinding> {
    let c_name = CString::new(name).ok()?;
    let c_desc = CString::new(description).ok()?;
    let data = Box::into_raw(Box::new(action));
    let id = unsafe {
        obs_hotkey_register_source(
            source_ptr,
            c_name.as_ptr(),
            c_desc.as_ptr(),
            Some(hotkey_callback),
            data.cast(),
        )
    };
    Some(HotkeyBinding { id, data })
}

struct GtTitleSource {
    source_ptr: *mut obs_sys::obs_source_t,
    state: Arc<Mutex<SourceState>>,
    reg_id: u64,
    hotkeys: Vec<HotkeyBinding>,
    requests: Sender<LoadRequest>,
    results: Receiver<LoadResult>,
    textures: Vec<GpuSprite>,
    effect: *mut obs_sys::gs_effect_t,
    effect_failed: bool,
}

impl Sourceable for GtTitleSource {
    fn get_id() -> ObsString {
        obs_string!("gt_title")
    }

    fn get_type() -> SourceType {
        SourceType::Input
    }

    fn create(create: &mut CreatableSourceContext<Self>, source: SourceRef) -> Self {
        let (requests, request_rx) = mpsc::channel();
        let (result_tx, results) = mpsc::channel();
        if let Err(error) = thread::Builder::new()
            .name("gt-title-load".to_string())
            .spawn(move || load_worker(request_rx, result_tx))
        {
            log::error!("GT Title failed to start the loader thread: {error}");
        }
        let path = read_string(&create.settings, "file").unwrap_or_default();
        let saved_file = read_string(&create.settings, "loaded_file");
        let reset_to_defaults = saved_file
            .as_deref()
            .is_some_and(|saved| saved != path.as_str());
        let storyboard = if reset_to_defaults {
            String::new()
        } else {
            read_string(&create.settings, "storyboard").unwrap_or_default()
        };
        let channel = create
            .settings
            .get::<i64>("overlay_channel")
            .unwrap_or(1)
            .clamp(0, 4) as u8;
        let was_on_air = create.settings.get::<bool>("on_air").unwrap_or(false);
        let generation = u64::from(!path.is_empty());
        if generation == 1 {
            let _ = requests.send(LoadRequest {
                generation,
                path: path.clone(),
                reset_to_defaults,
            });
        }
        let state = Arc::new(Mutex::new(SourceState {
            session: None,
            path,
            generation,
            storyboard,
            on_air: if was_on_air {
                OnAirState::On
            } else {
                OnAirState::Off
            },
        }));
        // `obs-wrapper` builds `SourceRef` with `obs_source_get_ref`. Keeping
        // `SourceRef` inside `GtTitleSource` creates a reference-count cycle
        // that prevents OBS from ever destroying the source when deleted.
        // Extract the non-owning raw pointer and release `SourceRef` now.
        let source_ptr = unsafe { source.as_ptr_mut() };
        drop(source);
        let reg_id = registry::register(
            Arc::clone(&state),
            requests.clone(),
            source_ptr,
            channel,
            was_on_air,
        );
        let mut hotkeys = Vec::new();
        for (name, desc, action) in [
            (
                "gt_title.transition_in",
                "Transition In",
                HotkeyAction::TransitionIn(reg_id),
            ),
            (
                "gt_title.transition_out",
                "Transition Out",
                HotkeyAction::TransitionOut(reg_id),
            ),
            (
                "gt_title.next_page",
                "Next Page",
                HotkeyAction::NextPage(reg_id),
            ),
            (
                "gt_title.prev_page",
                "Previous Page",
                HotkeyAction::PrevPage(reg_id),
            ),
        ] {
            if let Some(binding) = bind_hotkey(source_ptr, name, desc, action) {
                hotkeys.push(binding);
            }
        }
        for page in 1..=10 {
            if let Some(binding) = bind_hotkey(
                source_ptr,
                &format!("gt_title.page_{page}"),
                &format!("Page {page}"),
                HotkeyAction::Page(reg_id, page),
            ) {
                hotkeys.push(binding);
            }
        }
        Self {
            source_ptr,
            state,
            reg_id,
            hotkeys,
            requests,
            results,
            textures: Vec::new(),
            effect: std::ptr::null_mut(),
            effect_failed: false,
        }
    }
}

impl Drop for GtTitleSource {
    fn drop(&mut self) {
        for binding in self.hotkeys.drain(..) {
            unsafe {
                obs_hotkey_unregister(binding.id);
                if !binding.data.is_null() {
                    drop(Box::from_raw(binding.data));
                }
            }
        }
        registry::unregister(self.reg_id);
        if !self.textures.is_empty() || !self.effect.is_null() {
            unsafe {
                obs_enter_graphics();
                self.textures.clear();
                if !self.effect.is_null() {
                    gs_effect_destroy(self.effect);
                    self.effect = std::ptr::null_mut();
                }
                obs_leave_graphics();
            }
        }
    }
}

impl GetNameSource for GtTitleSource {
    fn get_name() -> ObsString {
        obs_string!("GT Title")
    }
}

impl GetWidthSource for GtTitleSource {
    fn get_width(&mut self) -> u32 {
        let state = lock(&self.state);
        state
            .session
            .as_ref()
            .map(|session| session.size().0)
            .unwrap_or(1920)
            .max(1)
    }
}

impl GetHeightSource for GtTitleSource {
    fn get_height(&mut self) -> u32 {
        let state = lock(&self.state);
        state
            .session
            .as_ref()
            .map(|session| session.size().1)
            .unwrap_or(1080)
            .max(1)
    }
}

impl GetDefaultsSource for GtTitleSource {
    fn get_defaults(settings: &mut DataObj) {
        settings.set_default::<ObsString>("file", "");
        settings.set_default::<bool>("reload", false);
        settings.set_default::<bool>("play_out", false);
        settings.set_default::<ObsString>("storyboard", "");
        settings.set_default::<i64>("overlay_channel", 1);
        settings.set_default::<bool>("on_air", false);
    }
}

impl GetPropertiesSource for GtTitleSource {
    fn get_properties(&mut self) -> Properties {
        let ui = UiText::current();
        let mut properties = Properties::new();
        properties.add(
            obs_string!("file"),
            obs_text(ui.file),
            PathProp::new(PathType::File).with_filter(obs_string!("GT Title (*.gtzip *.gtxml)")),
        );
        properties.add(obs_string!("reload"), obs_text(ui.reload), BoolProp);
        {
            let mut ch_list = properties.add_list::<i64>(
                obs_string!("overlay_channel"),
                obs_text(ui.overlay_channel),
                false,
            );
            ch_list.push(obs_string!("None"), 0);
            ch_list.push(obs_string!("O1"), 1);
            ch_list.push(obs_string!("O2"), 2);
            ch_list.push(obs_string!("O3"), 3);
            ch_list.push(obs_string!("O4"), 4);
        }
        let boards_and_fields = {
            let state = lock(&self.state);
            state.session.as_ref().map(|session| {
                (
                    session
                        .storyboards()
                        .iter()
                        .map(|board| (board.id.clone(), board.label.clone(), board.kind))
                        .collect::<Vec<_>>(),
                    session.fields(),
                )
            })
        };
        if let Some((boards, fields)) = boards_and_fields {
            if !boards.is_empty() {
                let mut list = properties.add_list::<ObsString>(
                    obs_string!("storyboard"),
                    obs_text(ui.storyboard),
                    false,
                );
                for (id, label, kind) in boards {
                    let shown = if label.is_empty() {
                        id.clone()
                    } else {
                        format!("{label} ({})", kind_name(kind))
                    };
                    list.push(obs_text(&shown), obs_text(&id));
                }
            }
            for field in fields {
                let name = if field.name.is_empty() {
                    field.key.clone()
                } else {
                    field.name.clone()
                };
                properties.add(
                    obs_text(&setting_key("text", &field.key)),
                    obs_text(&format!("{name} ({})", ui.text_suffix)),
                    TextProp::new(TextType::Multiline),
                );
                properties.add(
                    obs_text(&setting_key("font", &field.key)),
                    obs_text(&format!("{name} ({})", ui.font_suffix)),
                    FontProp,
                );
            }
        }
        properties.add(obs_string!("play_out"), obs_text(ui.play_out), BoolProp);
        properties
    }
}

impl UpdateSource for GtTitleSource {
    fn update(&mut self, settings: &mut DataObj, _context: &mut GlobalContext) {
        let reload = take_bool(settings, "reload");
        let play_out = take_bool(settings, "play_out");
        let path = read_string(settings, "file").unwrap_or_default();
        let storyboard = read_string(settings, "storyboard").unwrap_or_default();
        let channel = settings
            .get::<i64>("overlay_channel")
            .unwrap_or(1)
            .clamp(0, 4) as u8;
        registry::sync_channel(self.reg_id, channel);
        let mut state = lock(&self.state);
        let path_changed = path != state.path;
        if path_changed {
            if let Some(prev) = state.session.as_ref() {
                clear_session_settings(settings, prev);
            }
            erase_setting(settings, "storyboard");
            erase_setting(settings, "loaded_file");
            state.path = path.clone();
            state.storyboard.clear();
        }
        let storyboard_changed = !path_changed && storyboard != state.storyboard;
        if !path_changed {
            state.storyboard = storyboard;
        }
        if path.is_empty() {
            if path_changed {
                state.generation = state.generation.wrapping_add(1);
                state.session = None;
                registry::bump_revision();
            }
            return;
        }
        if reload || path_changed {
            state.generation = state.generation.wrapping_add(1);
            let generation = state.generation;
            drop(state);
            let _ = self.requests.send(LoadRequest {
                generation,
                path,
                reset_to_defaults: path_changed,
            });
            return;
        }
        let storyboard_id = state.storyboard.clone();
        let mut active_change: Option<bool> = None;
        {
            let inner = &mut *state;
            if let Some(session) = inner.session.as_mut() {
                if storyboard_changed {
                    select_storyboard(session, &storyboard_id);
                }
                if play_out {
                    if inner.on_air != OnAirState::Off {
                        inner.on_air = OnAirState::TransitioningOut;
                        session.play_out();
                    }
                    active_change = Some(false);
                } else if storyboard_changed {
                    inner.on_air = OnAirState::On;
                    play_storyboard_id(session, &storyboard_id);
                    active_change = Some(true);
                }
                apply_overrides(session, settings, false);
            }
        }
        drop(state);
        if let Some(active) = active_change {
            registry::set_active(self.reg_id, active);
        }
        registry::bump_revision();
    }
}

impl VideoTickSource for GtTitleSource {
    fn video_tick(&mut self, seconds: f32) {
        let mut refresh = false;
        while let Ok(message) = self.results.try_recv() {
            match message {
                LoadResult::Ready {
                    generation,
                    mut session,
                    reset_to_defaults,
                } => {
                    let (current, path, storyboard) = {
                        let state = lock(&self.state);
                        (
                            state.generation,
                            state.path.clone(),
                            state.storyboard.clone(),
                        )
                    };
                    if generation != current {
                        continue;
                    }
                    if let Some(mut settings) = source_settings(self.source_ptr) {
                        let saved_file = read_string(&settings, "loaded_file");
                        let should_reset = reset_to_defaults
                            || saved_file
                                .as_deref()
                                .is_some_and(|saved| saved != path.as_str());
                        if should_reset {
                            reset_settings_to_session(&mut settings, &session, &path);
                        } else {
                            settings.set_string("loaded_file", path.as_str());
                            select_storyboard(&mut session, &storyboard);
                            apply_overrides(&mut session, &settings, true);
                            seed_settings(&mut settings, &session);
                        }
                    }
                    log_warnings(&path, &session);
                    let (width, height) = session.size();
                    log::info!("GT Title loaded {path} ({width}x{height})");
                    let mut state = lock(&self.state);
                    if state.generation == generation {
                        if state.storyboard.is_empty()
                            && let Some(index) = session.selected_storyboard()
                            && let Some(board) = session.storyboards().get(index)
                        {
                            state.storyboard = board.id.clone();
                        }
                        state.session = Some(*session);
                        refresh = true;
                    }
                }
                LoadResult::Failed {
                    generation,
                    path,
                    message,
                } => {
                    let state = lock(&self.state);
                    if state.generation == generation {
                        log::error!(
                            "GT Title failed to load {path}: {message}. The previous scene is unchanged."
                        );
                    }
                }
            }
        }
        {
            let mut state = lock(&self.state);
            let inner = &mut *state;
            if let Some(session) = inner.session.as_mut() {
                session.tick(seconds);
                if inner.on_air == OnAirState::TransitioningOut
                    && matches!(session.transport(), Transport::Ended | Transport::Stopped)
                {
                    inner.on_air = OnAirState::Off;
                }
            }
        }
        if refresh {
            registry::bump_revision();
            if !self.source_ptr.is_null() {
                unsafe { obs_source_update_properties(self.source_ptr) }
            }
        }
    }
}

impl VideoRenderSource for GtTitleSource {
    fn video_render(&mut self, _context: &mut GlobalContext, _render: &mut VideoRenderContext) {
        ensure_effect(&mut self.effect, &mut self.effect_failed);
        let state = lock(&self.state);
        if state.on_air == OnAirState::Off {
            return;
        }
        let Some(session) = state.session.as_ref() else {
            return;
        };
        sync_textures(&mut self.textures, session.rasters());
        draw_sprites(self.effect, &self.textures, session.sprites());
    }
}

impl MediaPlayPauseSource for GtTitleSource {
    fn play_pause(&mut self, pause: bool) {
        let mut turned_on = false;
        {
            let mut state = lock(&self.state);
            let inner = &mut *state;
            let Some(session) = inner.session.as_mut() else {
                return;
            };
            if pause {
                session.pause(true);
                return;
            }
            session.pause(false);
            if inner.on_air != OnAirState::On
                || matches!(session.transport(), Transport::Stopped | Transport::Ended)
            {
                inner.on_air = OnAirState::On;
                session.play_in();
                turned_on = true;
            }
        }
        if turned_on {
            registry::set_active(self.reg_id, true);
        }
    }
}

impl MediaRestartSource for GtTitleSource {
    fn restart(&mut self) {
        {
            let mut state = lock(&self.state);
            state.on_air = OnAirState::On;
            if let Some(session) = state.session.as_mut() {
                session.play_in();
            }
        }
        registry::set_active(self.reg_id, true);
    }
}

impl MediaStopSource for GtTitleSource {
    fn stop(&mut self) {
        {
            let mut state = lock(&self.state);
            if state.on_air != OnAirState::Off {
                state.on_air = OnAirState::TransitioningOut;
                if let Some(session) = state.session.as_mut() {
                    session.play_out();
                }
            }
        }
        registry::set_active(self.reg_id, false);
    }
}

impl MediaGetStateSource for GtTitleSource {
    fn get_state(&mut self) -> MediaState {
        let state = lock(&self.state);
        match state.session.as_ref().map(Session::transport) {
            Some(Transport::Playing) => MediaState::Playing,
            Some(Transport::Paused) => MediaState::Paused,
            Some(Transport::Ended) => MediaState::Ended,
            Some(Transport::Stopped) => MediaState::Stopped,
            None => MediaState::None,
        }
    }
}

impl MediaGetDurationSource for GtTitleSource {
    fn get_duration(&mut self) -> i64 {
        let state = lock(&self.state);
        state
            .session
            .as_ref()
            .map(|session| (session.duration() * 1000.0).round() as i64)
            .unwrap_or(0)
    }
}

impl MediaGetTimeSource for GtTitleSource {
    fn get_time(&mut self) -> i64 {
        let state = lock(&self.state);
        state
            .session
            .as_ref()
            .map(|session| (session.elapsed() * 1000.0).round() as i64)
            .unwrap_or(0)
    }
}

impl MediaSetTimeSource for GtTitleSource {
    fn set_time(&mut self, milliseconds: i64) {
        let mut state = lock(&self.state);
        if let Some(session) = state.session.as_mut() {
            session.seek(milliseconds.max(0) as f32 / 1000.0);
        }
    }
}

impl Module for GtTitleModule {
    fn new(context: ModuleRef) -> Self {
        Self { context }
    }

    fn get_ctx(&self) -> &ModuleRef {
        &self.context
    }

    fn load(&mut self, load_context: &mut LoadContext) -> bool {
        let _ = Logger::new().with_promote_debug(true).init();
        let source = load_context
            .create_source_builder::<GtTitleSource>()
            .enable_get_name()
            .enable_get_width()
            .enable_get_height()
            .enable_get_properties()
            .enable_get_defaults()
            .enable_update()
            .enable_video_tick()
            .enable_video_render()
            .enable_media_play_pause()
            .enable_media_restart()
            .enable_media_stop()
            .enable_media_get_state()
            .enable_media_get_duration()
            .enable_media_get_time()
            .enable_media_set_time()
            .with_icon(Icon::Text)
            .with_output_flags(OBS_SOURCE_CUSTOM_DRAW)
            .build();
        load_context.register_source(source);
        true
    }

    fn post_load(&mut self) {
        dock::register_dock();
    }

    fn unload(&mut self) {
        dock::unregister_dock();
    }

    fn description() -> ObsString {
        obs_string!("vMix GT Title native renderer plugin")
    }

    fn name() -> ObsString {
        obs_string!("GT Title")
    }

    fn author() -> ObsString {
        obs_string!("MikanseiLaboratory")
    }
}

/// Minimum OBS Studio API version required by this plugin (OBS 30.0.0).
///
/// All `libobs` and `obs-frontend-api` APIs used by this plugin (including
/// `obs_frontend_add_dock_by_id`, `obs_hotkey_register_source`, and the
/// `obs_source_info` struct layout) are stable from OBS 30.0.0 through OBS 33.x.
/// Reporting 30.0.0 lets OBS 30, 31, 32, and 33 load the plugin instead of
/// rejecting it when `obs-sys`'s `LIBOBS_API_VER` (32.2.1) is newer than the
/// running OBS Studio version.
const MIN_OBS_API_VER: u32 = 30 << 24;

static mut OBS_MODULE: Option<GtTitleModule> = None;
static mut LOAD_CONTEXT: Option<LoadContext> = None;

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_set_pointer(raw: *mut obs_sys::obs_module_t) {
    let module = ModuleRef::from_raw(raw).ok().map(GtTitleModule::new);
    unsafe {
        OBS_MODULE = module;
    }
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_current_module() -> *mut obs_sys::obs_module_t {
    unsafe {
        let slot = &raw const OBS_MODULE;
        if let Some(module) = (*slot).as_ref() {
            module.get_ctx().get_raw()
        } else {
            panic!("Could not get current module!");
        }
    }
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_ver() -> u32 {
    MIN_OBS_API_VER
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_load() -> bool {
    unsafe {
        let slot = &raw mut OBS_MODULE;
        let module = (*slot).as_mut().expect("Could not get current module!");
        let mut context = LoadContext::new();
        let ret = module.load(&mut context);
        LOAD_CONTEXT = Some(context);
        ret
    }
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_unload() {
    unsafe {
        let slot = &raw mut OBS_MODULE;
        let module = (*slot).as_mut().expect("Could not get current module!");
        module.unload();
    }
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_post_load() {
    unsafe {
        let slot = &raw mut OBS_MODULE;
        let module = (*slot).as_mut().expect("Could not get current module!");
        module.post_load();
    }
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_name() -> *const std::os::raw::c_char {
    GtTitleModule::name().as_ptr()
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_description() -> *const std::os::raw::c_char {
    GtTitleModule::description().as_ptr()
}

#[allow(clippy::missing_safety_doc)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn obs_module_author() -> *const std::os::raw::c_char {
    GtTitleModule::author().as_ptr()
}

struct UiText {
    file: &'static str,
    reload: &'static str,
    overlay_channel: &'static str,
    storyboard: &'static str,
    text_suffix: &'static str,
    font_suffix: &'static str,
    play_out: &'static str,
}

impl UiText {
    fn current() -> Self {
        if is_japanese_locale() {
            Self {
                file: "GT Title ファイル",
                reload: "再読み込み",
                overlay_channel: "オーバーレイチャンネル",
                storyboard: "ストーリーボード",
                text_suffix: "テキスト",
                font_suffix: "フォント",
                play_out: "TransitionOut を再生",
            }
        } else {
            Self {
                file: "GT Title File",
                reload: "Reload",
                overlay_channel: "Overlay Channel",
                storyboard: "Storyboard",
                text_suffix: "Text",
                font_suffix: "Font",
                play_out: "Play TransitionOut",
            }
        }
    }
}

fn is_japanese_locale() -> bool {
    let ptr = unsafe { obs_get_locale() };
    if ptr.is_null() {
        return false;
    }
    let locale = unsafe { CStr::from_ptr(ptr) }.to_string_lossy();
    locale
        .get(..2)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("ja"))
}

fn load_worker(requests: Receiver<LoadRequest>, results: Sender<LoadResult>) {
    while let Ok(request) = requests.recv() {
        let result = match Session::load_path_blocking(&request.path) {
            Ok(session) => LoadResult::Ready {
                generation: request.generation,
                session: Box::new(session),
                reset_to_defaults: request.reset_to_defaults,
            },
            Err(error) => LoadResult::Failed {
                generation: request.generation,
                path: request.path,
                message: error.to_string(),
            },
        };
        if results.send(result).is_err() {
            break;
        }
    }
}

pub(crate) fn lock(state: &Mutex<SourceState>) -> MutexGuard<'_, SourceState> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn setting_key_cstr(prefix: &str, key: &str) -> Option<CString> {
    CString::new(setting_key(prefix, key)).ok()
}

fn read_string(settings: &DataObj, key: &str) -> Option<String> {
    settings
        .get::<ObsString>(key)
        .map(|value| value.as_str().to_string())
}

fn take_bool(settings: &mut DataObj, key: &str) -> bool {
    let enabled = settings.get::<bool>(key).unwrap_or(false);
    if enabled {
        settings.set_bool(key, false);
    }
    enabled
}

fn obs_text(value: &str) -> ObsString {
    ObsString::from(value.replace('\0', ""))
}

fn source_settings(source_ptr: *mut obs_sys::obs_source_t) -> Option<DataObj<'static>> {
    if source_ptr.is_null() {
        return None;
    }
    unsafe { DataObj::from_raw_unchecked(obs_source_get_settings(source_ptr)) }
}

fn set_obj(settings: &mut DataObj, key: &str, object: &DataObj) {
    let key = obs_text(key);
    unsafe { obs_data_set_obj(settings.as_ptr_mut(), key.as_ptr(), object.as_ptr_mut()) }
}

fn erase_setting(settings: &mut DataObj, key: &str) {
    let key = obs_text(key);
    unsafe { obs_data_erase(settings.as_ptr_mut(), key.as_ptr()) }
}

fn clear_session_settings(settings: &mut DataObj, session: &Session) {
    for field in session.fields() {
        erase_setting(settings, &setting_key("text", &field.key));
        erase_setting(settings, &setting_key("font", &field.key));
    }
}

fn reset_settings_to_session(settings: &mut DataObj, session: &Session, path: &str) {
    settings.set_string("loaded_file", path);
    if let Some(index) = session.selected_storyboard()
        && let Some(board) = session.storyboards().get(index)
    {
        settings.set_string("storyboard", board.id.as_str());
    } else {
        erase_setting(settings, "storyboard");
    }
    for field in session.fields() {
        let text_key = setting_key("text", &field.key);
        settings.set_string(text_key.as_str(), field.text.as_str());
        let font_key = setting_key("font", &field.key);
        let font = font_object(&field.font);
        set_obj(settings, &font_key, &font);
    }
}

fn apply_overrides(session: &mut Session, settings: &DataObj, immediate: bool) {
    let fields = session.fields();
    for field in fields {
        let font_key = setting_key("font", &field.key);
        if let Some(font_data) = settings.get::<DataObj>(font_key.as_str())
            && let Some(choice) = font_choice(&font_data)
        {
            session.apply_font(&field.key, choice);
        }
        let text_key = setting_key("text", &field.key);
        if let Some(text) = read_string(settings, &text_key) {
            if immediate {
                session.apply_text(&field.key, &text);
            } else {
                session.edit_text(&field.key, &text);
            }
        }
    }
}

fn seed_settings(settings: &mut DataObj, session: &Session) {
    if read_string(settings, "storyboard").is_none()
        && let Some(index) = session.selected_storyboard()
        && let Some(board) = session.storyboards().get(index)
    {
        settings.set_string("storyboard", board.id.as_str());
    }
    for field in session.fields() {
        let text_key = setting_key("text", &field.key);
        if read_string(settings, &text_key).is_none() {
            settings.set_string(text_key.as_str(), field.text.as_str());
        }
        let font_key = setting_key("font", &field.key);
        if settings.get::<DataObj>(font_key.as_str()).is_none() {
            let font = font_object(&field.font);
            set_obj(settings, &font_key, &font);
        }
    }
}

fn select_storyboard(session: &mut Session, id: &str) {
    if id.is_empty() {
        return;
    }
    let index = session
        .storyboards()
        .iter()
        .position(|board| board.id == id);
    session.select_storyboard(index);
}

fn play_storyboard_id(session: &mut Session, id: &str) {
    if id.is_empty() {
        return;
    }
    if let Some(index) = session
        .storyboards()
        .iter()
        .position(|board| board.id == id)
    {
        session.play_storyboard(index);
    }
}

fn font_choice(font: &DataObj) -> Option<FontChoice> {
    let family = read_string(font, "face").unwrap_or_default();
    if family.is_empty() {
        return None;
    }
    let style = read_string(font, "style").unwrap_or_else(|| "Regular".to_string());
    let size = font.get::<i64>("size").unwrap_or(32).max(1) as f32;
    let flags = font.get::<i64>("flags").unwrap_or(0) as u32;
    Some(FontChoice {
        family,
        style,
        size,
        bold: flags & OBS_FONT_BOLD != 0,
        italic: flags & OBS_FONT_ITALIC != 0,
        underline: flags & OBS_FONT_UNDERLINE != 0,
        strikeout: flags & OBS_FONT_STRIKEOUT != 0,
    })
}

fn font_object(font: &FontChoice) -> DataObj<'_> {
    let mut object = DataObj::new();
    object.set_string("face", font.family.as_str());
    object.set_string("style", font.style.as_str());
    object.set_int("size", font.size.round().max(1.0) as i64);
    let mut flags = 0;
    if font.bold {
        flags |= OBS_FONT_BOLD;
    }
    if font.italic {
        flags |= OBS_FONT_ITALIC;
    }
    if font.underline {
        flags |= OBS_FONT_UNDERLINE;
    }
    if font.strikeout {
        flags |= OBS_FONT_STRIKEOUT;
    }
    object.set_int("flags", i64::from(flags));
    object
}

fn log_warnings(path: &str, session: &Session) {
    for warning in session.warnings() {
        let object = warning.object.as_deref().unwrap_or("-");
        log::warn!(
            "GT Title [{path}] {} ({object}): {}",
            warning.code,
            warning.message
        );
    }
}

fn kind_name(kind: StoryKind) -> &'static str {
    match kind {
        StoryKind::TransitionIn => "TransitionIn",
        StoryKind::TransitionOut => "TransitionOut",
        StoryKind::Continuous => "Continuous",
        StoryKind::DataChangeIn => "DataChangeIn",
        StoryKind::DataChangeOut => "DataChangeOut",
        StoryKind::Other => "Other",
    }
}

fn ensure_effect(effect: &mut *mut obs_sys::gs_effect_t, failed: &mut bool) {
    if !effect.is_null() || *failed {
        return;
    }
    let Ok(source) = CString::new(EFFECT) else {
        log::error!("GT Title effect source contains an interior nul");
        *failed = true;
        return;
    };
    let name = c"gt_title.effect";
    let mut error = std::ptr::null_mut();
    let created = unsafe { gs_effect_create(source.as_ptr(), name.as_ptr(), &mut error) };
    if created.is_null() {
        let message = if error.is_null() {
            "unknown effect error".to_string()
        } else {
            unsafe { CStr::from_ptr(error).to_string_lossy().into_owned() }
        };
        log::error!("GT Title effect failed to compile: {message}");
        if !error.is_null() {
            unsafe { bfree(error.cast()) }
        }
        *failed = true;
        return;
    }
    if !error.is_null() {
        unsafe { bfree(error.cast()) }
    }
    *effect = created;
}

fn sync_textures(textures: &mut Vec<GpuSprite>, rasters: &[Raster]) {
    textures.retain(|texture| rasters.iter().any(|raster| raster.id == texture.id));
    for raster in rasters {
        if raster.width == 0 || raster.height == 0 {
            continue;
        }
        let needed = raster.width as usize * raster.height as usize * 4;
        if raster.rgba.len() < needed {
            continue;
        }
        if let Some(existing) = textures.iter_mut().find(|texture| texture.id == raster.id) {
            let same_size = existing.texture.width() == raster.width
                && existing.texture.height() == raster.height;
            if existing.revision == raster.revision && same_size {
                continue;
            }
            if !same_size {
                existing.texture =
                    GraphicsTexture::new(raster.width, raster.height, GraphicsColorFormat::RGBA);
            }
            existing
                .texture
                .set_image(&raster.rgba[..needed], raster.width * 4, false);
            existing.revision = raster.revision;
        } else {
            let mut texture =
                GraphicsTexture::new(raster.width, raster.height, GraphicsColorFormat::RGBA);
            texture.set_image(&raster.rgba[..needed], raster.width * 4, false);
            textures.push(GpuSprite {
                id: raster.id.clone(),
                revision: raster.revision,
                texture,
            });
        }
    }
}

fn draw_sprites(effect: *mut obs_sys::gs_effect_t, textures: &[GpuSprite], sprites: &[DrawSprite]) {
    if effect.is_null() {
        return;
    }
    unsafe {
        let image = gs_effect_get_param_by_name(effect, c"image".as_ptr());
        let mask_image = gs_effect_get_param_by_name(effect, c"mask_image".as_ptr());
        let color = gs_effect_get_param_by_name(effect, c"color".as_ptr());
        let sprite_size = gs_effect_get_param_by_name(effect, c"sprite_size".as_ptr());
        let xform_pos = gs_effect_get_param_by_name(effect, c"xform_pos".as_ptr());
        let xform_rs = gs_effect_get_param_by_name(effect, c"xform_rs".as_ptr());
        let mask_rect = gs_effect_get_param_by_name(effect, c"mask_rect".as_ptr());
        let clip_rect = gs_effect_get_param_by_name(effect, c"clip_rect".as_ptr());
        if image.is_null()
            || color.is_null()
            || sprite_size.is_null()
            || xform_pos.is_null()
            || xform_rs.is_null()
            || clip_rect.is_null()
        {
            return;
        }
        for sprite in sprites {
            let Some(texture) = textures
                .iter()
                .find(|texture| texture.id == sprite.raster_id)
            else {
                continue;
            };
            if sprite.src_w == 0 || sprite.src_h == 0 {
                continue;
            }
            let mask_tex = sprite
                .mask_raster_id
                .as_deref()
                .and_then(|id| textures.iter().find(|t| t.id == id));
            let masked = mask_tex.is_some() && !mask_image.is_null() && !mask_rect.is_null();
            let tech = if masked {
                c"DrawMasked".as_ptr()
            } else {
                c"Draw".as_ptr()
            };
            let opacity = sprite.opacity.clamp(0.0, 1.0);
            let tint = vec4_of([opacity, opacity, opacity, opacity]);
            let size_vec = vec4_of([sprite.src_w as f32, sprite.src_h as f32, 0.0, 0.0]);
            let rad = sprite.rotation_deg.to_radians();
            let pos_vec = vec4_of([
                sprite.x - sprite.center_x,
                sprite.y - sprite.center_y,
                sprite.center_x,
                sprite.center_y,
            ]);
            let rs_vec = vec4_of([rad.cos(), rad.sin(), sprite.scale_x, sprite.scale_y]);
            let clip_vec = match sprite.clip_rect {
                Some(clip) => vec4_of([clip.x, clip.y, clip.x + clip.w, clip.y + clip.h]),
                None => vec4_of([-1.0e9, -1.0e9, 1.0e9, 1.0e9]),
            };
            gs_effect_set_vec4(color, &tint);
            gs_effect_set_vec4(sprite_size, &size_vec);
            gs_effect_set_vec4(xform_pos, &pos_vec);
            gs_effect_set_vec4(xform_rs, &rs_vec);
            gs_effect_set_vec4(clip_rect, &clip_vec);
            gs_effect_set_texture(image, texture.texture.as_ptr());
            if let Some(mask) = mask_tex
                && masked
            {
                let mrect = vec4_of([
                    sprite.mask_x,
                    sprite.mask_y,
                    1.0 / sprite.mask_w.max(1.0),
                    1.0 / sprite.mask_h.max(1.0),
                ]);
                gs_effect_set_vec4(mask_rect, &mrect);
                gs_effect_set_texture(mask_image, mask.texture.as_ptr());
            }
            apply_blend(sprite.blend);
            gs_matrix_push();
            gs_matrix_translate3f(sprite.center_x, sprite.center_y, 0.0);
            gs_matrix_rotaa4f(0.0, 0.0, 1.0, rad);
            gs_matrix_scale3f(sprite.scale_x, sprite.scale_y, 1.0);
            gs_matrix_translate3f(sprite.x - sprite.center_x, sprite.y - sprite.center_y, 0.0);
            while gs_effect_loop(effect, tech) {
                gs_draw_sprite_subregion(
                    texture.texture.as_ptr(),
                    0,
                    sprite.src_x,
                    sprite.src_y,
                    sprite.src_w,
                    sprite.src_h,
                );
            }
            gs_matrix_pop();
        }
        gs_reset_blend_state();
    }
}

fn apply_blend(blend: Blend) {
    let (src, dest) = match blend {
        Blend::Additive => (gs_blend_type_GS_BLEND_ONE, gs_blend_type_GS_BLEND_ONE),
        Blend::Replace => (gs_blend_type_GS_BLEND_ONE, gs_blend_type_GS_BLEND_ZERO),
        Blend::Normal => (
            gs_blend_type_GS_BLEND_ONE,
            gs_blend_type_GS_BLEND_INVSRCALPHA,
        ),
    };
    unsafe { gs_blend_function(src, dest) }
}

fn vec4_of(values: [f32; 4]) -> obs_sys::vec4 {
    unsafe {
        let mut value: obs_sys::vec4 = std::mem::zeroed();
        value.__bindgen_anon_1.ptr = values;
        value
    }
}
