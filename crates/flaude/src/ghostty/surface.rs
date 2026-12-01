//! `ghostty_surface_t` wrapper (SPEC §4.3.4).

use crate::tabs::TabId;
use ghostty_sys as sys;
use std::cell::Cell;
use std::ffi::CString;
use std::os::raw::c_void;
use std::path::PathBuf;

/// Non-owning, `Copy` reference to a live surface. Valid until the owning
/// [`Surface`] is dropped; the controller clears every copy before that.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SurfaceHandle(pub sys::ghostty_surface_t);

pub struct SurfaceOptions {
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    /// `true` for the first tab of the window, `false` for later ones.
    pub first: bool,
    pub wait_after_command: bool,
    pub scale: f64,
    /// Replace the login shell (debug aid; `None` = user's shell).
    pub command: Option<String>,
    /// Text typed into the new surface as if the user typed it, then submitted (SPEC
    /// §3.9.5); `None` starts an idle shell.
    pub initial_input: Option<String>,
}

/// Owning surface. Dropping frees the surface (and kills the child process).
pub struct Surface {
    handle: SurfaceHandle,
    /// Boxed `TabId` handed to libghostty as surface userdata; freed after the surface.
    userdata: *mut TabId,
    /// The scheme last pushed to libghostty (libghostty has no getter; the debug driver
    /// asserts against this record).
    scheme_dark: Cell<bool>,
}

impl Surface {
    /// Create a surface rendering into `nsview` (an `NSView*`).
    pub fn new(
        app: sys::ghostty_app_t,
        nsview: *mut c_void,
        tab: TabId,
        opts: &SurfaceOptions,
    ) -> Option<Surface> {
        // C strings must outlive the `ghostty_surface_new` call.
        let cwd = opts
            .cwd
            .as_ref()
            .and_then(|p| CString::new(p.to_string_lossy().as_bytes()).ok());
        let env_c: Vec<(CString, CString)> = opts
            .env
            .iter()
            .filter_map(|(k, v)| {
                Some((
                    CString::new(k.as_str()).ok()?,
                    CString::new(v.as_str()).ok()?,
                ))
            })
            .collect();
        let mut env_vars: Vec<sys::ghostty_env_var_s> = env_c
            .iter()
            .map(|(k, v)| sys::ghostty_env_var_s {
                key: k.as_ptr(),
                value: v.as_ptr(),
            })
            .collect();

        let command = opts
            .command
            .as_ref()
            .and_then(|c| CString::new(c.as_str()).ok());
        // `--run` was validated (no control characters except tab), so the C string cannot
        // be cut short by an interior NUL (SPEC §3.9.5).
        let initial_input = opts
            .initial_input
            .as_ref()
            .and_then(|text| CString::new(text.as_str()).ok());
        let userdata = Box::into_raw(Box::new(tab));
        // SAFETY: plain constructor returning a fully initialised config struct.
        let mut cfg = unsafe { sys::ghostty_surface_config_new() };
        cfg.platform_tag = sys::GHOSTTY_PLATFORM_MACOS;
        cfg.platform = sys::ghostty_platform_u {
            macos: sys::ghostty_platform_macos_s { nsview },
        };
        cfg.userdata = userdata as *mut c_void;
        cfg.scale_factor = opts.scale;
        cfg.working_directory = cwd.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        cfg.command = command.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        cfg.env_vars = env_vars.as_mut_ptr();
        cfg.env_var_count = env_vars.len();
        cfg.wait_after_command = opts.wait_after_command;
        cfg.initial_input = initial_input
            .as_ref()
            .map_or(std::ptr::null(), |c| c.as_ptr());
        cfg.context = if opts.first {
            sys::GHOSTTY_SURFACE_CONTEXT_WINDOW
        } else {
            sys::GHOSTTY_SURFACE_CONTEXT_TAB
        };

        // SAFETY: `cfg` points at `cwd`/`env_c`/`env_vars`/`initial_input`, all alive until
        // after this call; `nsview` is a live NSView on the main thread; libghostty copies
        // what it keeps.
        let raw = unsafe { sys::ghostty_surface_new(app, &cfg) };
        if raw.is_null() {
            // SAFETY: reclaim the box we just leaked; libghostty did not keep it.
            drop(unsafe { Box::from_raw(userdata) });
            return None;
        }
        Some(Surface {
            handle: SurfaceHandle(raw),
            userdata,
            scheme_dark: Cell::new(false),
        })
    }

    pub fn handle(&self) -> SurfaceHandle {
        self.handle
    }

    /// Push the scheme to libghostty and remember it (this inherent method shadows the
    /// `SurfaceHandle` one reached through `Deref`, so the record stays with the owner).
    pub fn set_color_scheme(&self, dark: bool) {
        self.scheme_dark.set(dark);
        self.handle.set_color_scheme(dark);
    }

    /// The colour scheme last pushed with [`Surface::set_color_scheme`].
    #[cfg(debug_assertions)]
    pub fn color_scheme_is_dark(&self) -> bool {
        self.scheme_dark.get()
    }
}

impl std::ops::Deref for Surface {
    type Target = SurfaceHandle;
    fn deref(&self) -> &SurfaceHandle {
        &self.handle
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: we own the surface; no further use of the handle after this.
        unsafe { sys::ghostty_surface_free(self.handle.0) };
        // SAFETY: allocated by Box::into_raw in `new`; libghostty no longer references it.
        drop(unsafe { Box::from_raw(self.userdata) });
    }
}

impl SurfaceHandle {
    /// Terminal cell height in physical pixels.
    pub fn cell_height_px(self) -> f64 {
        // SAFETY: see `set_size`.
        let size = unsafe { sys::ghostty_surface_size(self.0) };
        f64::from(size.cell_height_px)
    }

    /// Whether the running program has captured the mouse (mouse reporting is on).
    pub fn mouse_captured(self) -> bool {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_mouse_captured(self.0) }
    }

    /// Type `text` into the terminal as if pasted (used for dropped files).
    pub fn text(self, text: &str) {
        // SAFETY: pointer/length describe `text`, which outlives the call.
        unsafe { sys::ghostty_surface_text(self.0, text.as_ptr() as *const _, text.len()) };
    }

    pub fn has_selection(self) -> bool {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_has_selection(self.0) }
    }

    /// The word under the force-click point and its top-left origin in points.
    pub fn quicklook_word(self) -> Option<(String, f64, f64)> {
        let mut text = sys::ghostty_text_s::default();
        // SAFETY: `text` is a valid out-struct, freed with `ghostty_surface_free_text` below.
        unsafe {
            if !sys::ghostty_surface_quicklook_word(self.0, &mut text) || text.text.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(text.text as *const u8, text.text_len);
            let word = String::from_utf8_lossy(bytes).into_owned();
            let origin = (text.tl_px_x, text.tl_px_y);
            sys::ghostty_surface_free_text(self.0, &mut text);
            Some((word, origin.0, origin.1))
        }
    }

    pub fn set_size(self, w_px: u32, h_px: u32) {
        // SAFETY: valid live surface, main thread (all methods below share this contract).
        unsafe { sys::ghostty_surface_set_size(self.0, w_px, h_px) };
    }

    pub fn set_content_scale(self, x: f64, y: f64) {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_set_content_scale(self.0, x, y) };
    }

    pub fn set_focus(self, focused: bool) {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_set_focus(self.0, focused) };
    }

    /// `true` = visible (matches Ghostty.app's `syncSurfaceTreeOcclusionState`).
    pub fn set_occlusion(self, visible: bool) {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_set_occlusion(self.0, visible) };
    }

    pub fn set_display_id(self, id: u32) {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_set_display_id(self.0, id) };
    }

    pub fn set_color_scheme(self, dark: bool) {
        let s = if dark {
            sys::GHOSTTY_COLOR_SCHEME_DARK
        } else {
            sys::GHOSTTY_COLOR_SCHEME_LIGHT
        };
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_set_color_scheme(self.0, s) };
    }

    pub fn needs_confirm_quit(self) -> bool {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_needs_confirm_quit(self.0) }
    }

    /// The foreground process of the tab's pty (its process-group leader), or `None` when
    /// libghostty does not know it (SPEC §3.10.2).
    pub fn foreground_pid(self) -> Option<i32> {
        // SAFETY: see `set_size`. Returns 0 when the foreground process is unknown.
        let pid = unsafe { sys::ghostty_surface_foreground_pid(self.0) };
        i32::try_from(pid).ok().filter(|pid| *pid > 0)
    }

    pub fn translation_mods(self, mods: sys::ghostty_input_mods_e) -> sys::ghostty_input_mods_e {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_key_translation_mods(self.0, mods) }
    }

    pub fn key(self, ev: sys::ghostty_input_key_s) -> bool {
        // SAFETY: `ev.text`, if non-null, is NUL-terminated and alive for this call.
        unsafe { sys::ghostty_surface_key(self.0, ev) }
    }

    /// Returns the binding flags if the event is a Ghostty binding.
    pub fn key_is_binding(self, ev: sys::ghostty_input_key_s) -> Option<u32> {
        let mut flags: sys::ghostty_binding_flags_e = 0;
        // SAFETY: `flags` is a valid out-pointer; `ev.text` as in `key`.
        let is = unsafe { sys::ghostty_surface_key_is_binding(self.0, ev, &mut flags) };
        is.then_some(flags)
    }

    pub fn preedit(self, s: Option<&str>) {
        match s {
            // SAFETY: pointer/length describe `s`, which outlives the call.
            Some(s) => unsafe {
                sys::ghostty_surface_preedit(self.0, s.as_ptr() as *const _, s.len())
            },
            // SAFETY: null/0 clears the preedit.
            None => unsafe { sys::ghostty_surface_preedit(self.0, std::ptr::null(), 0) },
        }
    }

    pub fn mouse_button(
        self,
        pressed: bool,
        button: sys::ghostty_input_mouse_button_e,
        mods: sys::ghostty_input_mods_e,
    ) -> bool {
        let state = if pressed {
            sys::GHOSTTY_MOUSE_PRESS
        } else {
            sys::GHOSTTY_MOUSE_RELEASE
        };
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_mouse_button(self.0, state, button, mods) }
    }

    pub fn mouse_pos(self, x: f64, y: f64, mods: sys::ghostty_input_mods_e) {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_mouse_pos(self.0, x, y, mods) };
    }

    pub fn mouse_scroll(self, dx: f64, dy: f64, mods: sys::ghostty_input_scroll_mods_t) {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_mouse_scroll(self.0, dx, dy, mods) };
    }

    pub fn mouse_pressure(self, stage: u32, pressure: f64) {
        // SAFETY: see `set_size`.
        unsafe { sys::ghostty_surface_mouse_pressure(self.0, stage, pressure) };
    }

    /// IME cursor rectangle in surface (top-left origin) points: `(x, y, w, h)`.
    pub fn ime_point(self) -> (f64, f64, f64, f64) {
        let (mut x, mut y, mut w, mut h) = (0.0, 0.0, 0.0, 0.0);
        // SAFETY: four valid out-pointers.
        unsafe { sys::ghostty_surface_ime_point(self.0, &mut x, &mut y, &mut w, &mut h) };
        (x, y, w, h)
    }

    pub fn binding_action(self, action: &str) -> bool {
        // SAFETY: pointer/length describe `action`, which outlives the call.
        unsafe {
            sys::ghostty_surface_binding_action(self.0, action.as_ptr() as *const _, action.len())
        }
    }

    /// Selected text with its UTF-16-ish offset range `(text, offset_start, offset_len)`.
    pub fn read_selection(self) -> Option<(String, u32, u32)> {
        let mut t = sys::ghostty_text_s::default();
        // SAFETY: `t` is a valid out-struct; freed with `ghostty_surface_free_text` below.
        unsafe {
            if !sys::ghostty_surface_read_selection(self.0, &mut t) {
                return None;
            }
            let s = if t.text.is_null() {
                String::new()
            } else {
                let bytes = std::slice::from_raw_parts(t.text as *const u8, t.text_len);
                String::from_utf8_lossy(bytes).into_owned()
            };
            let out = (s, t.offset_start, t.offset_len);
            sys::ghostty_surface_free_text(self.0, &mut t);
            Some(out)
        }
    }

    /// Only the selection's offset range `(offset_start, offset_len)`: the text libghostty
    /// returns is freed without being copied.
    pub fn selection_range(self) -> Option<(u32, u32)> {
        let mut t = sys::ghostty_text_s::default();
        // SAFETY: `t` is a valid out-struct; freed with `ghostty_surface_free_text` below.
        unsafe {
            if !sys::ghostty_surface_read_selection(self.0, &mut t) {
                return None;
            }
            let out = (t.offset_start, t.offset_len);
            sys::ghostty_surface_free_text(self.0, &mut t);
            Some(out)
        }
    }
}
