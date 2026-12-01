//! Answers control-socket requests on the main thread (SPEC §7.5.3).
//!
//! Only the typed fields of each request are used; hook payloads are never interpreted here
//! (the reducer reads the one field it knows about). Unknown tab ids are acknowledged and
//! ignored for hook events and `session.info`, and reported as `not_found` for tab commands.
//! `tab.new` input is untrusted: [`check_tab_new`] refuses it before any tab is created, and
//! titles are cleaned on both the `tab.new` and `tab.rename` paths.

use super::Controller;
use super::jobs::job_id_from_run;
use super::lifecycle::{MAX_TABS, TabSpec};
use crate::ipc::{self, Ipc};
use crate::tabs::TabId;
use flaude_proto::AgentKind;
use flaude_proto::protocol::{TabNewParams, TabPinParams, TabRenameParams};
use flaude_proto::{Request, Responder, TabInfo, TabListResult, clean_title, validate_run};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Why a `tab.new` request was refused: the error code and message sent back (SPEC §7.5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabNewError {
    /// Error code: `limit` (too many tabs) or `invalid_params`.
    pub code: &'static str,
    /// The message shown to the caller.
    pub message: String,
}

impl TabNewError {
    fn invalid(message: impl Into<String>) -> Self {
        TabNewError {
            code: "invalid_params",
            message: message.into(),
        }
    }
}

/// Check a `tab.new` request before any tab is created. `open_tabs` is the number of tabs
/// the app holds now: at [`MAX_TABS`] the request is refused, so a flood of `tab.new` cannot
/// exhaust resources. An explicit `cwd` must be an absolute path to an existing directory
/// (no silent fallback, SPEC §3.9.5); an absent one keeps the inheritance.
pub(crate) fn check_tab_new(params: &TabNewParams, open_tabs: usize) -> Result<(), TabNewError> {
    if open_tabs >= MAX_TABS {
        return Err(TabNewError {
            code: "limit",
            message: format!("too many tabs: Flaude holds at most {MAX_TABS}; close one first"),
        });
    }
    if let Some(run) = params.run.as_deref()
        && let Err(error) = validate_run(run)
    {
        return Err(TabNewError::invalid(error.to_string()));
    }
    check_cwd(params.cwd.as_deref()).map_err(TabNewError::invalid)
}

/// An explicitly given `cwd` must name an existing directory by absolute path.
fn check_cwd(cwd: Option<&str>) -> Result<(), String> {
    let Some(cwd) = cwd else {
        return Ok(());
    };
    let path = Path::new(cwd);
    if !path.is_absolute() {
        return Err(format!(
            "cwd must be an absolute path to an existing directory, not {cwd:?}"
        ));
    }
    if !path.is_dir() {
        return Err(format!("cwd is not an existing directory: {cwd:?}"));
    }
    Ok(())
}

/// The custom title of a new tab, cleaned (control characters dropped, at most
/// [`flaude_proto::MAX_TITLE_CHARS`] characters); `None` when nothing is left, so a `--run`
/// tab still gets its command's name.
pub(crate) fn new_tab_title(raw: Option<&str>) -> Option<String> {
    let cleaned = clean_title(raw?);
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Parse the text form of a tab id.
pub(crate) fn parse_tab_id(text: &str) -> Option<TabId> {
    uuid::Uuid::parse_str(text.trim()).ok().map(TabId)
}

impl Controller {
    /// Start listening and remember the environment every tab shell should receive. A socket
    /// that cannot be created (bad fallback directory, unusable run dir) shows a notice pill
    /// in addition to the log line, so agent status never fails silently.
    pub fn start_ipc(&self) {
        let Some(run_dir) = ipc::run_dir() else {
            self.show_notice("No run directory for the control socket; agent status is disabled");
            return;
        };
        let started = Ipc::start(&run_dir, deliver_to_main);
        match started {
            Ok(ipc) => {
                self.set_agent_env(ipc.socket_path());
                *self.ipc.borrow_mut() = Some(ipc);
            }
            Err(error) => {
                self.show_notice(&format!(
                    "Control socket unavailable; agent status is disabled ({error})"
                ));
            }
        }
    }

    /// Unbind the socket (quit).
    pub(crate) fn stop_ipc(&self) {
        let taken = self.ipc.borrow_mut().take();
        drop(taken);
    }

    fn set_agent_env(&self, socket: &std::path::Path) {
        let mut env = vec![("FLAUDE_SOCKET".to_string(), socket.display().to_string())];
        let exe = std::env::current_exe().ok();
        if let Some(ctl) = exe.as_deref().and_then(ipc::ctl_path_beside) {
            env.push(("FLAUDE_CTL".into(), ctl.display().to_string()));
            env.push(("PATH".into(), path_with_ctl_dir(&ctl)));
        }
        *self.agent_env.borrow_mut() = env;
    }

    /// The path of `flaude-ctl` for the setup alert, if it ships beside the app.
    pub fn ctl_path(&self) -> Option<PathBuf> {
        let env = self.agent_env.borrow();
        let (_, value) = env.iter().find(|(name, _)| name == "FLAUDE_CTL")?;
        Some(PathBuf::from(value))
    }

    /// Answer one control-socket request on the main thread (SPEC §7.5.3).
    pub fn handle_request(self: &Rc<Self>, request: Request, responder: Responder) {
        match request {
            Request::Ping => responder.ok_empty(),
            Request::TabList => responder.ok_value(&self.tab_list()),
            Request::TabNew(params) => self.ipc_tab_new(&params, responder),
            Request::TabFocus(params) => self.ipc_tab_focus(&params.tab_id, responder),
            Request::TabRename(params) => self.ipc_tab_rename(&params, responder),
            Request::TabPin(params) => self.ipc_tab_pin(&params, responder, true),
            Request::TabUnpin(params) => self.ipc_tab_pin(&params, responder, false),
            Request::AgentEvent(event) => {
                if let Some(id) = parse_tab_id(&event.tab_id).filter(|id| self.has_tab(*id)) {
                    self.on_agent_event(id, &event);
                }
                responder.ok_empty();
            }
            Request::SessionInfo(params) => {
                if let Some(id) = parse_tab_id(&params.tab_id).filter(|id| self.has_tab(*id)) {
                    self.on_session_info(id, &params);
                }
                responder.ok_empty();
            }
        }
    }

    fn has_tab(&self, id: TabId) -> bool {
        self.store.read(|store| store.get(id).is_some())
    }

    fn tab_list(&self) -> TabListResult {
        let active = self.active_id();
        let tabs = self.store.read(|store| {
            let describe = |tab: &crate::tabs::Tab| TabInfo {
                id: tab.id.to_string(),
                title: tab.title().to_string(),
                cwd: tab.cwd.display().to_string(),
                status: tab.status.name().to_string(),
                active: active == Some(tab.id),
                agent_kind: (tab.agent.kind != AgentKind::Shell)
                    .then(|| tab.agent.kind.name().to_string()),
                parent_id: tab.parent.map(|id| id.to_string()),
                pinned: tab.pinned,
                color: tab.color.explicit,
            };
            store.tabs().iter().map(describe).collect()
        });
        TabListResult { tabs }
    }

    fn tab_info(&self, id: TabId) -> Option<TabInfo> {
        let list = self.tab_list();
        let wanted = id.to_string();
        list.tabs.into_iter().find(|tab| tab.id == wanted)
    }

    /// `tab.new` (SPEC §3.9.5): refuse what [`check_tab_new`] rejects (too many tabs, a bad
    /// `run` or `cwd`), nest under `parent_tab_id` when it names a live tab, default `cwd`
    /// to the parent's current directory, and start the shell with `run` as `initial_input`.
    fn ipc_tab_new(&self, params: &TabNewParams, responder: Responder) {
        let open_tabs = self.store.read(|store| store.len());
        if let Err(error) = check_tab_new(params, open_tabs) {
            responder.error(error.code, error.message);
            return;
        }
        let parent = params
            .parent_tab_id
            .as_deref()
            .and_then(parse_tab_id)
            .filter(|id| self.has_tab(*id));
        // A spawned tab inherits the parent's *current* directory (SPEC §3.9.5).
        if let Some(parent) = parent {
            self.refresh_cwd_now(parent);
        }
        let cwd = params.cwd.as_deref().map(PathBuf::from).or_else(|| {
            parent.and_then(|id| {
                self.store
                    .read(|store| store.get(id).map(|tab| tab.cwd.clone()))
            })
        });
        let spec = TabSpec {
            id: None,
            cwd,
            custom_title: new_tab_title(params.title.as_deref()),
            activate: true,
            parent,
            run: params.run.clone(),
            job: job_id_from_run(params.run.as_deref()),
            pinned: false,
            pin_cwd: None,
            color: None,
        };
        let Some(id) = self.open_tab(spec) else {
            responder.error("internal", "could not create the tab");
            return;
        };
        match self.tab_info(id) {
            Some(info) => responder.ok_value(&info),
            None => responder.error("internal", "tab vanished"),
        }
    }

    fn ipc_tab_focus(&self, tab_id: &str, responder: Responder) {
        match parse_tab_id(tab_id).filter(|id| self.has_tab(*id)) {
            Some(id) => {
                self.activate(id);
                responder.ok_empty();
            }
            None => responder.error("not_found", "no such tab"),
        }
    }

    /// `tab.pin` / `tab.unpin` (SPEC §3.17.3). An unknown id is reported, not ignored, so a
    /// script can tell.
    fn ipc_tab_pin(&self, params: &TabPinParams, responder: Responder, pin: bool) {
        match parse_tab_id(&params.tab_id).filter(|id| self.has_tab(*id)) {
            Some(id) => {
                self.set_pinned(id, pin);
                responder.ok_empty();
            }
            None => responder.error("not_found", "no such tab"),
        }
    }

    /// `tab.rename` (SPEC §7.6.3): the title comes over the socket, so it is cleaned first.
    fn ipc_tab_rename(&self, params: &TabRenameParams, responder: Responder) {
        match parse_tab_id(&params.tab_id).filter(|id| self.has_tab(*id)) {
            Some(id) => {
                self.store
                    .update(|store| store.rename(id, &clean_title(&params.title)));
                responder.ok_empty();
            }
            None => responder.error("not_found", "no such tab"),
        }
    }
}

/// `PATH` with the directory of `flaude-ctl` first, so `flaude-ctl` resolves inside tabs.
fn path_with_ctl_dir(ctl: &std::path::Path) -> String {
    let existing = std::env::var_os("PATH");
    path_with_dir(ctl.parent(), existing.as_deref())
}

/// `dir` followed by the entries of `existing`. A `PATH` entry cannot contain `:`, so a
/// directory that does (an app moved under a folder with a colon in its name) is left out
/// with a warning and the user's own `PATH` is kept whole: the other way round, the join
/// failed and every tab started with an empty `PATH`.
fn path_with_dir(dir: Option<&std::path::Path>, existing: Option<&std::ffi::OsStr>) -> String {
    let mut parts: Vec<PathBuf> = Vec::new();
    if let Some(dir) = dir {
        if dir.to_string_lossy().contains(':') {
            tracing::warn!(
                "flaude-ctl directory {} contains ':'; not added to PATH",
                dir.display()
            );
        } else {
            parts.push(dir.to_path_buf());
        }
    }
    if let Some(existing) = existing {
        parts.extend(std::env::split_paths(existing));
    }
    std::env::join_paths(parts)
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Runs on the forwarding thread: re-post the request to the main queue.
fn deliver_to_main(request: Request, responder: Responder) {
    dispatch2::DispatchQueue::main().exec_async(move || {
        let handled = super::controller();
        match handled {
            Some(controller) => controller.handle_request(request, responder),
            None => responder.error("internal", "app is shutting down"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{MAX_TABS, TabNewError, check_tab_new, new_tab_title, path_with_dir};
    use flaude_proto::MAX_TITLE_CHARS;
    use flaude_proto::protocol::TabNewParams;

    fn params(cwd: Option<&str>, run: Option<&str>) -> TabNewParams {
        TabNewParams {
            cwd: cwd.map(str::to_string),
            title: None,
            parent_tab_id: None,
            run: run.map(str::to_string),
        }
    }

    fn refusal(cwd: Option<&str>, run: Option<&str>) -> TabNewError {
        check_tab_new(&params(cwd, run), 0).unwrap_err()
    }

    #[test]
    fn an_explicit_cwd_must_be_an_absolute_existing_directory() {
        let dir = tempfile::tempdir_in(std::env::temp_dir()).unwrap();
        let file = dir.path().join("file.txt");
        std::fs::write(&file, "x").unwrap();
        // no cwd keeps the inheritance
        assert_eq!(check_tab_new(&params(None, None), 0), Ok(()));
        assert_eq!(check_tab_new(&params(dir.path().to_str(), None), 0), Ok(()));
        // a relative path is refused: the app would resolve it against its own cwd
        let error = refusal(Some("relative/dir"), None);
        assert_eq!(error.code, "invalid_params");
        assert!(
            error.message.contains("absolute") && error.message.contains("relative/dir"),
            "{}",
            error.message
        );
        // a missing directory is refused, not replaced by the default one
        let error = refusal(Some("/nonexistent/flaude-tabnew-test"), None);
        assert_eq!(error.code, "invalid_params");
        assert!(
            error.message.contains("not an existing directory"),
            "{}",
            error.message
        );
        // so is a file
        let error = refusal(file.to_str(), None);
        assert_eq!(error.code, "invalid_params");
        assert!(
            error.message.contains("not an existing directory"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_flood_of_tab_new_is_refused_at_the_limit() {
        assert_eq!(check_tab_new(&params(None, None), MAX_TABS - 1), Ok(()));
        let error = check_tab_new(&params(None, None), MAX_TABS).unwrap_err();
        assert_eq!(error.code, "limit");
        assert!(error.message.contains("100"), "{}", error.message);
        assert_eq!(
            check_tab_new(&params(None, None), MAX_TABS + 5)
                .unwrap_err()
                .code,
            "limit"
        );
    }

    #[test]
    fn a_tab_in_run_is_refused_like_any_other_control_character() {
        assert_eq!(check_tab_new(&params(None, Some("git co")), 0), Ok(()));
        let error = refusal(None, Some("git\tco"));
        assert_eq!(error.code, "invalid_params");
        assert!(
            error.message.contains("control character"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_new_tab_title_is_cleaned() {
        assert_eq!(
            new_tab_title(Some("Refactor\n auth")),
            Some("Refactor auth".into())
        );
        assert_eq!(new_tab_title(Some("\u{0}\n")), None);
        assert_eq!(new_tab_title(None), None);
        assert_eq!(
            new_tab_title(Some(&"ä".repeat(MAX_TITLE_CHARS + 40)))
                .map(|title| title.chars().count()),
            Some(MAX_TITLE_CHARS)
        );
    }

    #[test]
    fn the_ctl_directory_goes_first() {
        let path = path_with_dir(
            Some(std::path::Path::new(
                "/Applications/Flaude.app/Contents/MacOS",
            )),
            Some("/usr/bin:/bin".as_ref()),
        );
        assert_eq!(
            path,
            "/Applications/Flaude.app/Contents/MacOS:/usr/bin:/bin"
        );
    }

    #[test]
    fn a_directory_with_a_colon_is_skipped_and_the_path_is_kept() {
        let path = path_with_dir(
            Some(std::path::Path::new(
                "/Volumes/a:b/Flaude.app/Contents/MacOS",
            )),
            Some("/usr/bin:/bin".as_ref()),
        );
        assert_eq!(path, "/usr/bin:/bin", "an empty PATH would break every tab");
    }

    #[test]
    fn no_existing_path_still_yields_the_ctl_directory() {
        let path = path_with_dir(Some(std::path::Path::new("/opt/flaude")), None);
        assert_eq!(path, "/opt/flaude");
    }
}
