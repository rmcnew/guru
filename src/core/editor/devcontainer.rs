//! The devcontainer offer (plan `feature-devcontainer-detection` §4, §5.6): at startup guru
//! looks for a devcontainer configuration of the working directory and, once nothing else is
//! going on, asks whether to start it; `:Container detect` asks on demand.
//!
//! The question has two choices. "Do nothing", the default, closes it. "Start devcontainer"
//! picks a configuration when the project has several, asks the trust question about the
//! project unless it is trusted (the Dev Containers CLI runs the configuration's
//! `initializeCommand` on this machine), and runs the CLI as `:Container up` does; the
//! connection opens in the directory guru was started in, in the startup tab page if nothing
//! else has been opened there meanwhile.
//!
//! The question appears only when the editor is idle, so that it never takes a key typed for
//! something else: a key such as `s` is also a Normal-mode command. Once the user has typed,
//! the automatic offer is a message instead.

use contracts::*;

use super::files::{Prompt, PromptChoice, PromptPurpose};
use super::remote::{TabUse, UpOrigin, UpRequest};
use super::{Editor, MessageKind};
use crate::core::buffer::BufferKind;
use crate::core::devcontainer::{
    DetectMode, DevcontainerConfig, DevcontainerProject, workspace_in_container,
};
use crate::core::event::{DirectoryCheck, Effect};
use crate::core::location::{EnvId, EnvPath, Location};
use crate::core::picker::{PickTarget, PickerItem, PickerSource};
use crate::core::remote::ContainerUp;
use crate::core::text::make_visible;
use crate::core::trust::{TrustDecision, covers};

/// What `:Container detect` and `:Container up` say while the offer's flow runs.
pub(super) const QUESTION_OPEN: &str = "guru: the devcontainer question is already open";

/// The note the question shows when it returns because `folder`, whose decision covers the
/// project, is not trusted: it names the command that asks about that folder again (review
/// M-3), since `:Trust` without an argument may name another folder.
fn trust_note(folder: &EnvPath) -> String {
    let folder = make_visible(&folder.to_string()).into_owned();
    format!("Starting the devcontainer needs a trusted folder (:Trust {folder} asks again).")
}

/// What asked for the offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Origin {
    /// Startup.
    #[default]
    Auto,
    /// `:Container detect`.
    Command,
}

/// The step the offer's flow is in (plan §5.6.2).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum OfferState {
    /// Nothing is offered.
    #[default]
    Idle,
    /// Discovery runs from `dir`.
    Detecting {
        /// The working directory discovery began in.
        dir: EnvPath,
    },
    /// A project was found: the question is asked once the editor is idle, first with the
    /// note that starting needs a trusted folder if `note` names the folder not trusted.
    Offered {
        /// The question returns because this folder, whose decision covers the project, is
        /// not trusted.
        note: Option<EnvPath>,
    },
    /// The question is open.
    Asking,
    /// The picker of configurations is open.
    ChoosingConfig {
        /// The picker's id.
        picker: u64,
    },
    /// The trust question about the project's root is asked, or waits to be.
    AwaitingTrust,
    /// The Dev Containers CLI runs.
    Starting,
}

/// A project found, with the working directory discovery began in as guru names it (the
/// project's start is its canonical name).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    project: DevcontainerProject,
    dir: EnvPath,
}

/// The devcontainer offer's state.
#[derive(Debug, Clone, Default)]
pub(super) struct DevcontainerOffer {
    /// The step the flow is in.
    state: OfferState,
    /// The project found, in every state but Idle and Detecting.
    found: Option<Found>,
    /// What asked for the offer.
    origin: Origin,
    /// The question has been asked in this flow.
    shown: bool,
    /// A key was typed, or text pasted, outside a question since startup.
    typed: bool,
    /// The roots answered "Do nothing" in this session.
    declined: Vec<EnvPath>,
    /// The project discovery found last, whatever became of its offer: `:Trust` without an
    /// argument acts on its root (review M-3).
    known: Option<Found>,
    /// The location a started devcontainer opened and its workspace folder, until the check
    /// of the location answers (plan §5.5).
    opened: Option<(Location, Location)>,
    /// `[container] detect`.
    detect: DetectMode,
    /// guru runs inside a container.
    in_container: bool,
    /// guru was started with file or `+{command}` arguments.
    with_arguments: bool,
}

#[invariant(
    self.found.is_some() != matches!(self.state, OfferState::Idle | OfferState::Detecting { .. }),
    "the offer holds a project in every state but Idle and Detecting"
)]
impl DevcontainerOffer {
    /// No offer yet, with the setting `detect`, inside a container or not.
    pub(super) fn new(detect: DetectMode, in_container: bool) -> Self {
        Self {
            detect,
            in_container,
            ..Self::default()
        }
    }

    /// guru was started with file or `+{command}` arguments, or not.
    pub(super) fn set_arguments(&mut self, with_arguments: bool) {
        self.with_arguments = with_arguments;
    }

    /// A key was typed, or text pasted, outside a question.
    pub(super) fn note_typed(&mut self) {
        self.typed = true;
    }

    fn is_idle(&self) -> bool {
        self.state == OfferState::Idle
    }

    fn found(&self) -> Option<&Found> {
        self.found.as_ref()
    }

    /// Discovery starts from `dir`, for `origin`.
    fn detect(&mut self, dir: EnvPath, origin: Origin) {
        self.state = OfferState::Detecting { dir };
        self.found = None;
        self.origin = origin;
        self.shown = false;
    }

    /// A project was found: the question waits for the editor to be idle.
    fn offer(&mut self, found: Found) {
        self.found = Some(found);
        self.state = OfferState::Offered { note: None };
    }

    /// The flow ends.
    fn idle(&mut self) {
        self.state = OfferState::Idle;
        self.found = None;
    }

    /// Moves to `state`, a step with a project, which the flow has.
    fn advance(&mut self, state: OfferState) {
        if self.found.is_none() || matches!(state, OfferState::Idle | OfferState::Detecting { .. })
        {
            crate::core::violation::report(
                "DevcontainerOffer::advance",
                "the offer moves to a step with a project only while it holds one",
            );
            return;
        }
        self.state = state;
    }
}

impl Editor {
    /// The state file was read (trust decisions are known): discovery starts if guru offers
    /// automatically (plan §4.1).
    pub(super) fn devcontainer_state_loaded(&mut self) {
        let offer = &self.devcontainer;
        let automatic = match offer.detect {
            DetectMode::Never => false,
            DetectMode::Always => true,
            DetectMode::Auto => !offer.with_arguments && !offer.in_container,
        };
        // A `:Container up` already under way (`+Container up`) is the devcontainer the user
        // asked for: the offer would only ask about starting one again (review L-1).
        let container_up =
            self.remote.container_log.is_some() || self.remote.container_up_waiting.is_some();
        if !automatic || !offer.is_idle() || container_up {
            return;
        }
        let Some(dir) = self.current_dir().filter(|d| d.env.is_local()).cloned() else {
            return;
        };
        if self.saved_untrusted(&dir.path) {
            return;
        }
        self.devcontainer.detect(dir.path.clone(), Origin::Auto);
        self.effects
            .push(Effect::FindDevcontainer { dir: dir.path });
    }

    /// `:Container detect`: looks for a configuration from the working directory and asks the
    /// question, whatever the setting and earlier answers.
    pub(super) fn container_detect(&mut self) {
        if !self.devcontainer.is_idle() {
            self.error(QUESTION_OPEN);
            return;
        }
        if !self.container_up_free() {
            return;
        }
        let Some(dir) = self.current_dir().cloned() else {
            self.error("guru: :Container detect needs a working directory");
            return;
        };
        if !dir.env.is_local() {
            self.error("guru: :Container detect looks in local folders");
            return;
        }
        self.devcontainer.detect(dir.path.clone(), Origin::Command);
        self.effects
            .push(Effect::FindDevcontainer { dir: dir.path });
    }

    /// Whether `path` is covered by a "Don't trust" decision of the state file.
    fn saved_untrusted(&self, path: &EnvPath) -> bool {
        self.trust
            .store
            .lookup(EnvId::Local, path)
            .is_some_and(|r| r.decision == TrustDecision::Untrusted)
    }

    /// Discovery from `dir` answered. An answer the flow does not wait for is ignored.
    pub(super) fn devcontainer_found(
        &mut self,
        dir: EnvPath,
        result: Result<Option<Box<DevcontainerProject>>, String>,
    ) {
        let waits = matches!(&self.devcontainer.state, OfferState::Detecting { dir: wanted } if *wanted == dir);
        if !waits {
            return;
        }
        let command = self.devcontainer.origin == Origin::Command;
        match result {
            Err(message) => {
                self.devcontainer.idle();
                if command {
                    self.error(format!(
                        "guru: could not look for a devcontainer configuration: {}",
                        make_visible(&message)
                    ));
                } else {
                    tracing::warn!(%message, "could not look for a devcontainer configuration");
                }
            }
            Ok(None) => {
                self.devcontainer.idle();
                if command {
                    self.info(format!(
                        "guru: no devcontainer configuration in {} or above",
                        make_visible(&dir.to_string())
                    ));
                }
            }
            Ok(Some(project)) => {
                let found = Found {
                    project: *project,
                    dir,
                };
                self.devcontainer.known = Some(found.clone());
                // No automatic offer for a project answered "Do nothing" or marked "Don't
                // trust", under the root's name or the working directory's (D4).
                let root = found.project.root();
                let held = self.devcontainer.declined.contains(root)
                    || [root, found.project.start(), &found.dir]
                        .into_iter()
                        .any(|path| self.saved_untrusted(path));
                if held && !command {
                    self.devcontainer.idle();
                } else {
                    self.devcontainer.offer(found);
                }
            }
        }
    }

    /// Asks the offer's question if a project was found and the editor is idle (plan
    /// §5.6.1); once the user has typed, the automatic offer is a message instead. Both wait
    /// for the editor to be idle, so that the message does not replace another view's or
    /// question's (review M-1).
    pub(super) fn next_devcontainer_offer(&mut self) {
        let OfferState::Offered { note } = &self.devcontainer.state else {
            return;
        };
        let note = note.clone();
        if !self.devcontainer_question_ready() {
            return;
        }
        let offer = &self.devcontainer;
        if offer.origin == Origin::Auto && !offer.shown && offer.typed {
            let root = offer
                .found()
                .map(|f| make_visible(&f.project.root().to_string()).into_owned())
                .unwrap_or_default();
            self.devcontainer.idle();
            self.info(format!(
                "guru: {root} has a devcontainer configuration; :Container detect offers to \
                 start it"
            ));
            return;
        }
        self.ask_devcontainer(note.as_ref());
    }

    /// Whether nothing else is going on, so that the question cannot take a key typed for
    /// something else (plan §5.6.1): Normal mode with no command under way (as a reload
    /// waits for, `ready_for_check`), no other view or question open or waiting, and no key
    /// queued, typed ones included (review M-1).
    fn devcontainer_question_ready(&self) -> bool {
        let views_closed = self.ready_for_check()
            && self.input.is_none()
            && self.picker.is_none()
            && self.popup.is_none();
        let no_keys_pending =
            self.typeahead.is_empty() && !self.holds_input() && self.startup_commands.is_none();
        let no_other_question = self.remote.askpass.is_none()
            && self.remote.queued.is_empty()
            && self.remote.container_log.is_none()
            && self.remote.container_up_waiting.is_none()
            && self.remote.startup.is_none()
            && !self.trust_questions_waiting()
            && !self.trust_config_diff_waiting()
            && !self.trust.project_pending
            && !self.agent_questions_waiting();
        views_closed && no_keys_pending && no_other_question
    }

    /// Asks the question about the project found, with the trusted-folder note about the
    /// folder `note` first, if any.
    fn ask_devcontainer(&mut self, note: Option<&EnvPath>) {
        let Some(found) = self.devcontainer.found() else {
            return;
        };
        let message = question(&found.project, note);
        self.devcontainer.shown = true;
        self.devcontainer.advance(OfferState::Asking);
        let choices = vec![
            PromptChoice {
                label: "Do nothing".into(),
                key: 'd',
            },
            PromptChoice {
                label: "Start devcontainer".into(),
                key: 's',
            },
        ];
        self.ask(Prompt { message, choices }, PromptPurpose::Devcontainer);
    }

    /// The question was answered: 0 "Do nothing", 1 "Start devcontainer".
    pub(super) fn devcontainer_answered(&mut self, picked: usize) {
        if self.devcontainer.state != OfferState::Asking {
            return;
        }
        let Some(found) = self.devcontainer.found().cloned() else {
            return;
        };
        if picked != 1 {
            let root = found.project.root().clone();
            if !self.devcontainer.declined.contains(&root) {
                self.devcontainer.declined.push(root);
            }
            self.devcontainer.idle();
            return;
        }
        let configs = found.project.configs();
        if configs.len() == 1 {
            self.devcontainer_start(0);
            return;
        }
        let root = found.project.root();
        let items = configs
            .iter()
            .enumerate()
            .map(|(index, config)| PickerItem {
                text: format!(
                    "{} \u{2014} {}",
                    label(config, root),
                    relative_file(config, root)
                ),
                target: PickTarget::DevcontainerConfig(index),
            })
            .collect();
        self.open_items_picker(PickerSource::DevcontainerConfigs, items);
        if let Some(picker) = self.picker.as_ref().map(|p| p.id()) {
            self.devcontainer
                .advance(OfferState::ChoosingConfig { picker });
        }
    }

    /// The picker `id` closed: if it lists the configurations, the question is asked again,
    /// unless a configuration was picked, which starts it.
    pub(super) fn devcontainer_picker_closed(&mut self, id: u64) {
        if self.devcontainer.state == (OfferState::ChoosingConfig { picker: id }) {
            self.devcontainer
                .advance(OfferState::Offered { note: None });
        }
    }

    /// Configuration `index` was picked from the list.
    pub(super) fn devcontainer_config_picked(&mut self, index: usize) {
        let offered = matches!(self.devcontainer.state, OfferState::Offered { .. });
        let known = self
            .devcontainer
            .found()
            .is_some_and(|f| index < f.project.configs().len());
        if offered && known {
            self.devcontainer_start(index);
        }
    }

    /// Starts configuration `index` of the project: in a trusted folder at once, after the
    /// trust question in an undecided one; a folder not trusted returns to the question.
    fn devcontainer_start(&mut self, index: usize) {
        let Some(found) = self.devcontainer.found().cloned() else {
            return;
        };
        let Some(config) = found.project.configs().get(index) else {
            return;
        };
        if !self.container_up_free() {
            self.devcontainer
                .advance(OfferState::Offered { note: None });
            return;
        }
        let root = found.project.root().clone();
        let start = found.project.start().clone();
        // A decision saved under the working directory's name, which may go through a link,
        // counts as one about the root.
        let refused = [&root, &start, &found.dir]
            .into_iter()
            .find_map(|path| self.refusing_folder(EnvId::Local, path));
        let request = UpRequest {
            workspace: root.clone(),
            config: Some(config.path().clone()),
            origin: UpOrigin::Offer {
                root: root.clone(),
                start,
            },
        };
        if let Some(folder) = refused {
            self.devcontainer
                .advance(OfferState::Offered { note: Some(folder) });
        } else if self.trust_of(EnvId::Local, &root) == Some(true) {
            self.start_container_up(request);
        } else {
            self.devcontainer.advance(OfferState::AwaitingTrust);
            self.wait_for_container_up_trust(request);
        }
    }

    /// The Dev Containers CLI starts for the offer.
    pub(super) fn devcontainer_starting(&mut self) {
        if self.devcontainer.found().is_some() {
            self.devcontainer.advance(OfferState::Starting);
        }
    }

    /// The trust question the start waited for was not answered "Trust": the offer's
    /// question returns, with the trusted-folder note about the folder whose decision covers
    /// the root (the root's own, or one above it).
    pub(super) fn devcontainer_trust_refused(&mut self) {
        if self.devcontainer.state != OfferState::AwaitingTrust {
            return;
        }
        let Some(root) = self.devcontainer.found().map(|f| f.project.root().clone()) else {
            return;
        };
        let folder = self.refusing_folder(EnvId::Local, &root).unwrap_or(root);
        self.devcontainer
            .advance(OfferState::Offered { note: Some(folder) });
    }

    /// The devcontainer started: its workspace folder opens, at the directory guru was
    /// started in (plan §5.5), in the startup tab page if it is still empty.
    pub(super) fn devcontainer_started(
        &mut self,
        up: &ContainerUp,
        root: &EnvPath,
        start: &EnvPath,
    ) {
        self.devcontainer.idle();
        let name = format!("container://{}", up.container);
        let folder = up
            .workspace
            .as_deref()
            .filter(|w| w.starts_with('/'))
            .and_then(|w| EnvPath::new(w).ok());
        let env = name.parse::<EnvId>().ok();
        let (Some(folder), Some(env)) = (folder, env) else {
            // The container's default directory, as for `:Container up`.
            self.open_env_tab(&name, TabUse::ReuseEmpty);
            return;
        };
        let path = workspace_in_container(&folder, root, start).unwrap_or_else(|| folder.clone());
        let location = Location::new(env.clone(), path);
        let workspace = Location::new(env, folder);
        if location != workspace {
            self.devcontainer.opened = Some((location.clone(), workspace));
        }
        self.open_location_tab(location, TabUse::ReuseEmpty);
    }

    /// The start failed: the flow ends (the output window shows the log).
    pub(super) fn devcontainer_start_failed(&mut self) {
        self.devcontainer.idle();
    }

    /// Whether `:Container up` may run now as far as the offer goes: an automatic offer not
    /// yet asked gives way to it, and ends.
    pub(super) fn devcontainer_yields_to_container_up(&mut self) -> bool {
        let offer = &self.devcontainer;
        if offer.is_idle() {
            return true;
        }
        let unasked = matches!(
            offer.state,
            OfferState::Detecting { .. } | OfferState::Offered { .. }
        );
        if offer.origin == Origin::Auto && unasked && !offer.shown {
            self.devcontainer.idle();
            return true;
        }
        false
    }

    /// Whether the current tab page shows only the empty buffer of startup: one window, with
    /// no working directory of its own nor the tab page's (`:lcd`, `:tcd`: review L-1),
    /// showing an unnamed, empty, unmodified buffer with no undo history.
    pub(super) fn startup_tab_reusable(&self) -> bool {
        self.tab.windows.is_empty()
            && self.tab.cwd.is_none()
            && self.window.cwd().is_none()
            && self.current_buffer().is_some_and(|buffer| {
                buffer.kind() == BufferKind::Scratch
                    && buffer.location().is_none()
                    && buffer.text().is_empty()
                    && !buffer.is_modified()
                    && buffer.undo_tree().is_empty()
            })
    }

    /// The root of the devcontainer project discovery found last, if `place` is a local path
    /// in it, by the root's canonical name or by the name of the working directory discovery
    /// began in (which may go through a link): `:Trust` acts on it (review M-3).
    pub(super) fn devcontainer_root_at(&self, place: &Location) -> Option<EnvPath> {
        let known = self.devcontainer.known.as_ref()?;
        let root = known.project.root();
        let inside = covers(root, &place.path) || covers(&known.dir, &place.path);
        (place.env.is_local() && inside).then(|| root.clone())
    }

    /// The check of `location` answered: if it is the subdirectory a started devcontainer
    /// opened and it is missing there, the tab page's directory becomes the workspace folder
    /// instead (plan §5.5). Returns whether that was done.
    pub(super) fn devcontainer_directory_checked(
        &mut self,
        location: &Location,
        check: &DirectoryCheck,
    ) -> bool {
        let Some((_, workspace)) = self
            .devcontainer
            .opened
            .take_if(|(opened, _)| opened == location)
        else {
            return false;
        };
        if matches!(check, DirectoryCheck::Directory(_)) {
            return false;
        }
        for tab in std::iter::once(&mut self.tab).chain(self.other_tabs.iter_mut()) {
            if tab.cwd.as_ref() == Some(location) {
                tab.cwd = Some(workspace.clone());
            }
        }
        self.effects.push(Effect::CheckDirectory {
            location: workspace.clone(),
        });
        self.set_message(
            MessageKind::Info,
            format!(
                "guru: {} is not in the container; the workspace folder opened: {}",
                make_visible(&location.to_string()),
                make_visible(&workspace.to_string())
            ),
        );
        self.update_file_registers();
        self.redraw = true;
        true
    }
}

/// The question about `project`: one line about its configurations, after the
/// trusted-folder note if `note`. Every part from outside guru is made visible first, so that
/// a line break in a name cannot add a line.
fn question(project: &DevcontainerProject, note: Option<&EnvPath>) -> String {
    let root = project.root();
    let shown_root = make_visible(&root.to_string()).into_owned();
    let mut message = String::new();
    if let Some(folder) = note {
        message.push_str(&trust_note(folder));
        message.push('\n');
    }
    match project.configs() {
        [only] => {
            message.push_str(&format!(
                "{shown_root} has a devcontainer configuration: {}",
                relative_file(only, root)
            ));
            if let Some(name) = only.name() {
                message.push_str(&format!(" (\"{}\")", make_visible(name)));
            }
        }
        configs => {
            let labels: Vec<String> = configs.iter().map(|c| label(c, root)).collect();
            message.push_str(&format!(
                "{shown_root} has {} devcontainer configurations: {}",
                configs.len(),
                labels.join(", ")
            ));
        }
    }
    message
}

/// The path of `config` relative to `root`, made visible.
fn relative_file(config: &DevcontainerConfig, root: &EnvPath) -> String {
    let path = config.path().as_bytes();
    let relative = path
        .strip_prefix(root.as_bytes())
        .map_or(path, |rest| rest.strip_prefix(b"/").unwrap_or(rest));
    make_visible(&String::from_utf8_lossy(relative)).into_owned()
}

/// What names `config` in a list: its name, else the folder under `.devcontainer` that holds
/// it, else its path relative to `root`; made visible.
fn label(config: &DevcontainerConfig, root: &EnvPath) -> String {
    if let Some(name) = config.name() {
        return make_visible(name).into_owned();
    }
    let relative = relative_file(config, root);
    let mut parts = relative.split('/');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(".devcontainer"), Some(folder), Some("devcontainer.json"), None) => folder.to_owned(),
        _ => relative,
    }
}

#[cfg(test)]
#[path = "devcontainer_tests.rs"]
mod tests;
