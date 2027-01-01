//! Tests of the devcontainer offer (plan `feature-devcontainer-detection` §8 P3): every
//! condition of §5.6.1 and every transition of §5.6.2, driven through `Editor::handle` with
//! the services' answers.

use std::sync::Arc;

use super::super::lsp_features::Popup;
use super::super::repeat::queue_keys;
use super::super::tests::keys;
use super::super::{EditorConfig, Startup, StartupFile, TYPEAHEAD_TIMER};
use super::*;
use crate::core::buffer::FileMetadata;
use crate::core::clock::ManualClock;
use crate::core::devcontainer::{DetectMode, DevcontainerConfig, DevcontainerProject};
use crate::core::event::{DirectoryCheck, FoundRecovery, LoadedFile, ServiceMessage};
use crate::core::event::{Event, TerminalEvent};
use crate::core::keymap::KeyInput;
use crate::core::location::{EnvId, EnvPath, Location};
use crate::core::picker::PickTarget;
use crate::core::remote::{AskpassKind, AskpassPrompt, ContainerUp, RemoteCommand, RemoteEvent};
use crate::core::state::SavedState;
use crate::core::text::{ByteCol, LineIdx, Position, Text};
use crate::core::trust::{SavedTrust, TrustDecision};

const APP: &str = "/home/me/app";

fn path(text: &str) -> EnvPath {
    EnvPath::new(text).expect("an absolute path")
}

/// guru started in `/home/me/app`, outside a container, with the default setting.
fn config() -> EditorConfig {
    EditorConfig {
        cwd: Some(path(APP)),
        home: Some(path("/home/me")),
        ..EditorConfig::default()
    }
}

fn with_detect(detect: DetectMode, in_container: bool) -> EditorConfig {
    EditorConfig {
        devcontainer_detect: detect,
        in_container,
        ..config()
    }
}

/// An editor started as `startup` says.
fn started(config: EditorConfig, startup: Startup) -> (Editor, Vec<Effect>) {
    let mut editor = Editor::new(config, Arc::new(ManualClock::default()));
    let effects = editor.start(startup);
    (editor, effects)
}

/// A file on the command line.
fn file_startup() -> Startup {
    Startup {
        files: vec![StartupFile::Located(Location::local(path(
            "/home/me/app/main.rs",
        )))],
        ..Startup::default()
    }
}

/// The state file was read, with `trust`.
fn state_loaded(editor: &mut Editor, trust: Vec<SavedTrust>) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::StateLoaded {
        state: Box::new(SavedState {
            trust,
            ..SavedState::default()
        }),
        notice: None,
    }))
}

/// A decision of the state file about `root`.
fn decision(root: &str, decision: TrustDecision) -> SavedTrust {
    SavedTrust {
        env: "local".into(),
        root: format!("file://{root}"),
        decision,
        config_hash: None,
        time: 1,
    }
}

/// The project has no `.guru/config.toml`.
fn no_project_config(editor: &mut Editor) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::ProjectConfigFound(None)))
}

/// The project in `/home/me/app` with `configs` (each a path below it and a name), found
/// from `start`.
fn project_from(start: &str, configs: &[(&str, Option<&str>)]) -> Box<DevcontainerProject> {
    let root = path(APP);
    let configs = configs
        .iter()
        .map(|(file, name)| {
            DevcontainerConfig::new(
                root.join(file.as_bytes()).expect("a path"),
                name.map(str::to_owned),
            )
        })
        .collect();
    Box::new(DevcontainerProject::new(root, path(start), configs).expect("a project"))
}

fn project(configs: &[(&str, Option<&str>)]) -> Box<DevcontainerProject> {
    project_from(APP, configs)
}

fn one_config() -> Box<DevcontainerProject> {
    project(&[(".devcontainer/devcontainer.json", Some("App"))])
}

/// Discovery from `dir` found `project`.
fn found(editor: &mut Editor, dir: &str, project: Box<DevcontainerProject>) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::DevcontainerFound {
        dir: path(dir),
        result: Ok(Some(project)),
    }))
}

/// The directory discovery is asked to start from, if it is.
fn finds(effects: &[Effect]) -> Option<EnvPath> {
    effects.iter().find_map(|e| match e {
        Effect::FindDevcontainer { dir } => Some(dir.clone()),
        _ => None,
    })
}

fn remote(editor: &mut Editor, event: RemoteEvent) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::Remote(Box::new(event))))
}

fn remote_commands(effects: &[Effect]) -> Vec<RemoteCommand> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Remote(command) => Some((**command).clone()),
            _ => None,
        })
        .collect()
}

fn container_ups(effects: &[Effect]) -> Vec<(EnvPath, Option<EnvPath>)> {
    remote_commands(effects)
        .into_iter()
        .filter_map(|c| match c {
            RemoteCommand::ContainerUp { workspace, config } => Some((workspace, config)),
            _ => None,
        })
        .collect()
}

fn checked_dirs(effects: &[Effect]) -> Vec<Location> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::CheckDirectory { location } => Some(location.clone()),
            _ => None,
        })
        .collect()
}

fn message(editor: &Editor) -> String {
    super::super::tests::shown_message(editor).unwrap_or_default()
}

/// The devcontainer question, if it is the one asked.
fn question(editor: &Editor) -> Option<String> {
    match &editor.prompt {
        Some((prompt, PromptPurpose::Devcontainer)) => {
            Some(format!("{}\n{}", prompt.message, prompt.choices_line()))
        }
        _ => None,
    }
}

/// [`question`], under another name for tests whose local variable hides it.
fn tests_question(editor: &Editor) -> Option<String> {
    question(editor)
}

fn asks(editor: &Editor) -> bool {
    question(editor).is_some()
}

/// guru started in the project with no arguments; its configurations were found once the
/// state file was read.
fn offered_with(config: EditorConfig, project: Box<DevcontainerProject>) -> Editor {
    let (mut editor, _) = started(config, Startup::default());
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), Some(path(APP)), "{effects:?}");
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, project);
    editor
}

fn offered() -> Editor {
    offered_with(config(), one_config())
}

/// `:Container detect` asked, and discovery has not answered yet.
fn detecting() -> Editor {
    let (mut editor, _) = started(with_detect(DetectMode::Never, false), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let effects = keys(&mut editor, ":Container detect<CR>");
    assert_eq!(finds(&effects), Some(path(APP)), "{effects:?}");
    editor
}

/// Reads the first file `effects` ask for: `fn main() {}`.
fn read_first_file(editor: &mut Editor, effects: &[Effect]) {
    let Some(Effect::LoadFile { buffer, .. }) = effects
        .iter()
        .find(|e| matches!(e, Effect::LoadFile { .. }))
        .cloned()
    else {
        panic!("a file is read: {effects:?}");
    };
    let _ = editor.handle(Event::Service(ServiceMessage::FileLoaded {
        buffer,
        result: Ok(LoadedFile {
            text: Text::from("fn main() {}\n"),
            metadata: FileMetadata::default(),
            bytes: 13,
        }),
    }));
}

fn container_up_done(editor: &mut Editor, workspace: Option<&str>) -> Vec<Effect> {
    remote(
        editor,
        RemoteEvent::ContainerUpDone(Ok(ContainerUp {
            container: "c0ffee".to_owned(),
            workspace: workspace.map(str::to_owned),
        })),
    )
}

fn container(path_in: &str) -> Location {
    let env: EnvId = "container://c0ffee".parse().expect("a container id");
    Location::new(env, path(path_in))
}

// -------------------------------------------------------------------------------------------
// When guru offers (§4.1).
// -------------------------------------------------------------------------------------------

#[test]
fn a_project_with_a_devcontainer_is_offered_once_the_state_file_is_read() {
    let (mut editor, effects) = started(config(), Startup::default());
    assert_eq!(finds(&effects), None);
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), Some(path(APP)));
    // The project configuration is looked for first.
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = no_project_config(&mut editor);
    assert_eq!(
        question(&editor).as_deref(),
        Some(
            "/home/me/app has a devcontainer configuration: .devcontainer/devcontainer.json \
             (\"App\")\n[D]o nothing, (S)tart devcontainer: "
        )
    );
}

#[test]
fn files_on_the_command_line_hold_the_offer_back() {
    let (mut editor, _) = started(config(), file_startup());
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), None, "{effects:?}");
}

#[test]
fn startup_commands_hold_the_offer_back() {
    let startup = Startup {
        commands: vec!["set ts=4".to_owned()],
        ..Startup::default()
    };
    let (mut editor, _) = started(config(), startup);
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), None, "{effects:?}");
}

#[test]
fn detect_always_offers_with_files() {
    let (mut editor, _) = started(with_detect(DetectMode::Always, false), file_startup());
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), Some(path(APP)), "{effects:?}");
}

#[test]
fn detect_always_offers_inside_a_container() {
    let editor = offered_with(with_detect(DetectMode::Always, true), one_config());
    assert!(asks(&editor));
}

#[test]
fn detect_never_offers_nothing() {
    let (mut editor, _) = started(with_detect(DetectMode::Never, false), Startup::default());
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), None, "{effects:?}");
    // An answer nobody asked for is ignored.
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
}

#[test]
fn no_offer_inside_a_container() {
    let (mut editor, _) = started(with_detect(DetectMode::Auto, true), Startup::default());
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), None, "{effects:?}");
}

#[test]
fn no_offer_in_a_remote_working_directory() {
    let mut config = config();
    config.cwd = None;
    let (mut editor, _) = started(config, Startup::default());
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), None, "{effects:?}");
}

#[test]
fn dont_trust_under_either_name_holds_the_offer_back() {
    // The working directory marked "Don't trust": discovery does not even run.
    let (mut editor, _) = started(config(), Startup::default());
    let effects = state_loaded(&mut editor, vec![decision(APP, TrustDecision::Untrusted)]);
    assert_eq!(finds(&effects), None, "{effects:?}");
    // The root marked under its canonical name, guru started under a link to it: the offer
    // is dropped once the root is known.
    let (mut editor, _) = started(
        EditorConfig {
            cwd: Some(path("/home/me/link")),
            ..config()
        },
        Startup::default(),
    );
    let effects = state_loaded(&mut editor, vec![decision(APP, TrustDecision::Untrusted)]);
    assert_eq!(finds(&effects), Some(path("/home/me/link")));
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, "/home/me/link", one_config());
    assert!(!asks(&editor));
    // `:Container detect` asks all the same, because the user asked.
    let _ = keys(&mut editor, ":Container detect<CR>");
    let _ = found(&mut editor, "/home/me/link", one_config());
    assert!(asks(&editor));
    // A decision saved under the link's name holds the start back.
    let (mut editor, _) = started(
        EditorConfig {
            cwd: Some(path("/home/me/link")),
            ..config()
        },
        Startup::default(),
    );
    let _ = state_loaded(
        &mut editor,
        vec![
            decision(APP, TrustDecision::Trusted),
            decision("/home/me/link", TrustDecision::Untrusted),
        ],
    );
    let _ = no_project_config(&mut editor);
    let _ = keys(&mut editor, ":Container detect<CR>");
    let _ = found(&mut editor, "/home/me/link", one_config());
    let effects = keys(&mut editor, "s");
    assert!(container_ups(&effects).is_empty(), "{effects:?}");
    // The note names the folder whose decision holds it back (review M-3).
    assert!(
        question(&editor).is_some_and(|q| q.starts_with(&trust_note(&path("/home/me/link")))),
        "{:?}",
        question(&editor)
    );
}

// -------------------------------------------------------------------------------------------
// When the question can be shown (§5.6.1).
// -------------------------------------------------------------------------------------------

#[test]
fn the_offer_waits_for_recovery_and_trust_questions() {
    // The trust question about the project configuration comes first; the key answering it
    // is not a key typed before the offer.
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let project = crate::core::trust::ProjectConfigFile {
        root: path(APP),
        path: path("/home/me/app/.guru/config.toml"),
        text: "[editor]\n".to_owned(),
        hash: "abc".to_owned(),
        commands: Vec::new(),
    };
    let _ = editor.handle(Event::Service(ServiceMessage::ProjectConfigFound(Some(
        Box::new(project),
    ))));
    let _ = found(&mut editor, APP, one_config());
    assert!(
        editor
            .prompt()
            .is_some_and(|p| p.message.starts_with("Trust the project")),
        "{:?}",
        editor.prompt()
    );
    let _ = keys(&mut editor, "n");
    assert!(asks(&editor), "{:?}", editor.prompt());

    // A recovery question (E325) comes first too.
    let (mut editor, effects) = started(with_detect(DetectMode::Always, false), file_startup());
    read_first_file(&mut editor, &effects);
    let buffer = editor.window().buffer();
    let _ = editor.handle(Event::Service(ServiceMessage::RecoveryFound {
        buffer,
        explicit: false,
        found: Some(Box::new(FoundRecovery {
            pid: 7,
            host: "box".to_owned(),
            in_use: true,
            text: None,
            fingerprint: None,
            lost: None,
            problem: None,
        })),
    }));
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, one_config());
    assert!(
        editor
            .prompt()
            .is_some_and(|p| p.message.starts_with("E325")),
        "{:?}",
        editor.prompt()
    );
    let _ = keys(&mut editor, "<Esc>");
    assert!(asks(&editor), "{:?}", editor.prompt());
}

#[test]
fn the_offer_waits_for_an_open_picker() {
    let mut editor = detecting();
    let _ = keys(&mut editor, ":Pick buffers<CR>");
    assert!(editor.picker().is_some());
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = keys(&mut editor, "<Esc>");
    assert!(asks(&editor));
}

#[test]
fn the_offer_waits_for_a_popup() {
    let mut editor = detecting();
    editor.popup = Some(Popup {
        lines: vec!["fn main()".to_owned()],
        anchor: Position::new(LineIdx::new(0), ByteCol::new(0)),
        top: 0,
    });
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = keys(&mut editor, "<Esc>");
    assert!(editor.popup.is_none());
    assert!(asks(&editor));
}

#[test]
fn the_offer_waits_for_a_pending_operator_or_count() {
    for pending in ["d", "2", "\"a"] {
        let mut editor = detecting();
        let _ = keys(&mut editor, pending);
        let _ = found(&mut editor, APP, one_config());
        assert!(!asks(&editor), "{pending}");
        let _ = keys(&mut editor, "<Esc>");
        assert!(asks(&editor), "{pending}");
    }
}

#[test]
fn the_offer_waits_for_a_mapping() {
    let mut editor = detecting();
    let _ = keys(&mut editor, ":nnoremap ,a l<CR>,");
    assert!(editor.waits_for_mapping());
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = editor.handle(Event::Timer(super::super::mappings::MAPPING_TIMER));
    assert!(asks(&editor));
}

#[test]
fn the_offer_waits_for_typeahead() {
    let mut editor = detecting();
    editor
        .typeahead
        .unrun(queue_keys(&[KeyInput::char('l')], 0, false));
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = editor.handle(Event::Timer(TYPEAHEAD_TIMER));
    assert!(!editor.has_typeahead());
    assert!(asks(&editor));
}

#[test]
fn the_offer_waits_for_askpass() {
    let mut editor = detecting();
    let _ = remote(
        &mut editor,
        RemoteEvent::Askpass(AskpassPrompt {
            id: 1,
            env: "ssh://build".parse().expect("an ssh id"),
            text: "Password:".to_owned(),
            kind: AskpassKind::Secret,
        }),
    );
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = keys(&mut editor, "<Esc>");
    assert!(asks(&editor), "{:?}", editor.prompt());
}

#[test]
fn the_offer_waits_for_startup_commands() {
    // The `+{command}` arguments wait for the file to be read.
    let startup = Startup {
        commands: vec!["2".to_owned()],
        ..file_startup()
    };
    let (mut editor, effects) = started(with_detect(DetectMode::Always, false), startup);
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let Some(Effect::LoadFile { buffer, .. }) = effects
        .iter()
        .find(|e| matches!(e, Effect::LoadFile { .. }))
        .cloned()
    else {
        panic!("the file is read: {effects:?}");
    };
    let _ = editor.handle(Event::Service(ServiceMessage::FileLoaded {
        buffer,
        result: Ok(LoadedFile {
            text: Text::from("one\ntwo\n"),
            metadata: FileMetadata::default(),
            bytes: 8,
        }),
    }));
    assert_eq!(editor.window().cursor().line, LineIdx::new(1));
    assert!(asks(&editor));
}

#[test]
fn container_up_at_startup_holds_the_offer_back() {
    // Review L-1: `+Container up` with `detect = "always"` is the devcontainer asked for; the
    // offer would only ask about starting one again once it ran.
    let startup = Startup {
        commands: vec!["Container up".to_owned()],
        ..Startup::default()
    };
    let (mut editor, _) = started(with_detect(DetectMode::Always, false), startup);
    let effects = state_loaded(&mut editor, Vec::new());
    assert_eq!(finds(&effects), None, "{effects:?}");
    let _ = no_project_config(&mut editor);
    assert!(
        editor
            .prompt()
            .is_some_and(|p| p.message.starts_with("Trust the project")),
        "{:?}",
        editor.prompt()
    );
    let effects = keys(&mut editor, "t");
    assert_eq!(container_ups(&effects), [(path(APP), None)]);
    let effects = container_up_done(&mut editor, Some("/workspaces/app"));
    assert_eq!(finds(&effects), None, "{effects:?}");
    assert!(!asks(&editor));
    assert!(editor.devcontainer.is_idle());
}

#[test]
fn keys_typed_before_the_offer_turn_it_into_a_message() {
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = keys(&mut editor, "ihello<Esc>");
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    assert_eq!(
        message(&editor),
        "guru: /home/me/app has a devcontainer configuration; :Container detect offers to \
         start it"
    );
    // The flow has ended: nothing is asked later.
    let _ = keys(&mut editor, "u");
    assert!(!asks(&editor));
}

#[test]
fn a_paste_before_the_offer_turns_it_into_a_message() {
    // Without bracketed paste, the terminal sends the same text as keys.
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = editor.handle(Event::Terminal(TerminalEvent::Paste("hello".to_owned())));
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    assert_eq!(
        message(&editor),
        "guru: /home/me/app has a devcontainer configuration; :Container detect offers to \
         start it"
    );
}

#[test]
fn a_paste_while_a_question_is_open_does_not_count() {
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let project = crate::core::trust::ProjectConfigFile {
        root: path(APP),
        path: path("/home/me/app/.guru/config.toml"),
        text: "[editor]\n".to_owned(),
        hash: "abc".to_owned(),
        commands: Vec::new(),
    };
    let _ = editor.handle(Event::Service(ServiceMessage::ProjectConfigFound(Some(
        Box::new(project),
    ))));
    // Pasted text does not answer the trust question, and is not typed elsewhere.
    let _ = editor.handle(Event::Terminal(TerminalEvent::Paste("text".to_owned())));
    assert!(!editor.devcontainer.typed);
    let _ = keys(&mut editor, "n");
    let _ = found(&mut editor, APP, one_config());
    assert!(asks(&editor));
}

#[test]
fn keys_answering_the_trust_question_do_not_count() {
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let project = crate::core::trust::ProjectConfigFile {
        root: path(APP),
        path: path("/home/me/app/.guru/config.toml"),
        text: "[editor]\n".to_owned(),
        hash: "abc".to_owned(),
        commands: Vec::new(),
    };
    let _ = editor.handle(Event::Service(ServiceMessage::ProjectConfigFound(Some(
        Box::new(project),
    ))));
    // "Not now" for the project configuration's folder: answered with a key.
    let _ = keys(&mut editor, "n");
    assert!(!editor.devcontainer.typed);
    let _ = found(&mut editor, APP, one_config());
    assert!(asks(&editor));
    // Starting returns at once: the folder is not trusted in this session.
    let _ = keys(&mut editor, "s");
    assert!(question(&editor).is_some_and(|q| q.starts_with(&trust_note(&path(APP)))));
    // "Don't trust" is kept, and holds the automatic offer back (D4).
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let project = crate::core::trust::ProjectConfigFile {
        root: path(APP),
        path: path("/home/me/app/.guru/config.toml"),
        text: "[editor]\n".to_owned(),
        hash: "abc".to_owned(),
        commands: Vec::new(),
    };
    let _ = editor.handle(Event::Service(ServiceMessage::ProjectConfigFound(Some(
        Box::new(project),
    ))));
    let _ = keys(&mut editor, "d");
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
}

// -------------------------------------------------------------------------------------------
// The answers (§4.3, §4.4).
// -------------------------------------------------------------------------------------------

#[test]
fn escape_does_nothing() {
    for key in ["<Esc>", "<CR>", "<C-c>", "d", "D"] {
        let mut editor = offered();
        let effects = keys(&mut editor, key);
        assert!(!asks(&editor), "{key}");
        assert!(editor.prompt().is_none(), "{key}");
        assert!(remote_commands(&effects).is_empty(), "{key}: {effects:?}");
        assert!(editor.devcontainer.is_idle(), "{key}");
    }
    // Other keys leave the question open.
    let mut editor = offered();
    let _ = keys(&mut editor, "x");
    assert!(asks(&editor));
}

#[test]
fn do_nothing_is_not_offered_again_this_session() {
    let mut editor = offered();
    let _ = keys(&mut editor, "d");
    assert_eq!(editor.devcontainer.declined, [path(APP)]);
    // An automatic offer for the same root is held back.
    editor.devcontainer.detect(path(APP), Origin::Auto);
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    assert!(editor.devcontainer.is_idle());
    // `:Container detect` still asks.
    let _ = keys(&mut editor, ":Container detect<CR>");
    let _ = found(&mut editor, APP, one_config());
    assert!(asks(&editor));
}

#[test]
fn start_in_a_trusted_folder_runs_the_cli_with_the_configuration() {
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, vec![decision(APP, TrustDecision::Trusted)]);
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, one_config());
    let effects = keys(&mut editor, "s");
    assert_eq!(
        container_ups(&effects),
        [(
            path(APP),
            Some(path("/home/me/app/.devcontainer/devcontainer.json"))
        )]
    );
    assert_eq!(
        message(&editor),
        "guru: starting the devcontainer of /home/me/app"
    );
    assert_eq!(editor.devcontainer.state, OfferState::Starting);
    // `:Container up` and `:Container detect` wait for it.
    let effects = keys(&mut editor, ":Container up<CR>");
    assert!(container_ups(&effects).is_empty());
    assert_eq!(message(&editor), "guru: :Container up is already running");
    let effects = keys(&mut editor, ":Container detect<CR>");
    assert_eq!(finds(&effects), None);
    assert_eq!(message(&editor), QUESTION_OPEN);
}

#[test]
fn start_in_an_undecided_folder_asks_the_trust_question_first() {
    let mut editor = offered();
    let effects = keys(&mut editor, "s");
    assert!(container_ups(&effects).is_empty(), "{effects:?}");
    let trust = editor.prompt().expect("the trust question");
    assert!(
        trust.message.starts_with("Trust the project /home/me/app?"),
        "{}",
        trust.message
    );
    assert!(
        trust.message.contains(
            "Starting the devcontainer would run the Dev Containers CLI in /home/me/app: its \
             devcontainer.json can run commands on this machine (initializeCommand) and give \
             the container any of its files."
        ),
        "{}",
        trust.message
    );
    let effects = keys(&mut editor, "t");
    assert_eq!(
        container_ups(&effects),
        [(
            path(APP),
            Some(path("/home/me/app/.devcontainer/devcontainer.json"))
        )]
    );
    assert_eq!(editor.devcontainer.state, OfferState::Starting);
}

#[test]
fn start_refused_by_trust_returns_to_the_choices() {
    for answer in ["n", "d"] {
        let mut editor = offered();
        let _ = keys(&mut editor, "s");
        let effects = keys(&mut editor, answer);
        assert!(container_ups(&effects).is_empty(), "{answer}");
        assert_eq!(
            question(&editor).as_deref(),
            Some(
                "Starting the devcontainer needs a trusted folder (:Trust /home/me/app asks \
                 again).\n/home/me/app has a devcontainer configuration: \
                 .devcontainer/devcontainer.json (\"App\")\n\
                 [D]o nothing, (S)tart devcontainer: "
            ),
            "{answer}"
        );
        // Starting again returns at once: the folder is not trusted in this session.
        let effects = keys(&mut editor, "s");
        assert!(container_ups(&effects).is_empty(), "{answer}");
        assert!(
            editor
                .prompt()
                .is_some_and(|p| p.message.starts_with(&trust_note(&path(APP))))
        );
    }
}

fn three_configs() -> Box<DevcontainerProject> {
    project(&[
        (".devcontainer/devcontainer.json", None),
        (".devcontainer.json", Some("Root")),
        (".devcontainer/rust/devcontainer.json", None),
    ])
}

#[test]
fn several_configurations_are_chosen_in_the_picker() {
    let mut editor = offered_with(config(), three_configs());
    assert_eq!(
        question(&editor).as_deref(),
        Some(
            "/home/me/app has 3 devcontainer configurations: .devcontainer/devcontainer.json, \
             Root, rust\n[D]o nothing, (S)tart devcontainer: "
        )
    );
    let effects = keys(&mut editor, "s");
    let picker = editor.picker().expect("the picker");
    assert_eq!(picker.source(), PickerSource::DevcontainerConfigs);
    assert_eq!(picker.source().title(), "Devcontainer configurations");
    let items = effects
        .iter()
        .find_map(|e| match e {
            Effect::PickerOpen {
                feed: crate::core::picker::PickerFeed::Items(items),
                ..
            } => Some(items.clone()),
            _ => None,
        })
        .expect("the configurations");
    let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            ".devcontainer/devcontainer.json \u{2014} .devcontainer/devcontainer.json",
            "Root \u{2014} .devcontainer.json",
            "rust \u{2014} .devcontainer/rust/devcontainer.json",
        ]
    );
    assert_eq!(items[2].target, PickTarget::DevcontainerConfig(2));
    assert!(!asks(&editor));
}

/// The picker of `editor` shows `items`, as the picker service would publish them.
fn publish(editor: &mut Editor, items: Vec<PickerItem>) {
    let id = editor.picker().map(|p| p.id()).expect("a picker");
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let _ = editor.handle(Event::Service(ServiceMessage::PickerResults(Box::new(
        crate::core::picker::PickerResults {
            id,
            items: items
                .into_iter()
                .map(|item| crate::core::picker::PickedItem {
                    item,
                    matched: Vec::new(),
                })
                .collect(),
            matched: total,
            total,
            running: false,
            note: None,
        },
    ))));
}

#[test]
fn picking_a_configuration_starts_it() {
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, vec![decision(APP, TrustDecision::Trusted)]);
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, three_configs());
    let _ = keys(&mut editor, "s");
    publish(
        &mut editor,
        vec![PickerItem {
            text: "rust".to_owned(),
            target: PickTarget::DevcontainerConfig(2),
        }],
    );
    let effects = keys(&mut editor, "<CR>");
    assert!(editor.picker().is_none());
    assert_eq!(
        container_ups(&effects),
        [(
            path(APP),
            Some(path("/home/me/app/.devcontainer/rust/devcontainer.json"))
        )]
    );
    assert!(!asks(&editor));
    assert_eq!(editor.devcontainer.state, OfferState::Starting);
}

#[test]
fn escape_in_the_configuration_list_asks_again() {
    let mut editor = offered_with(config(), three_configs());
    let _ = keys(&mut editor, "s");
    assert!(editor.picker().is_some());
    let _ = keys(&mut editor, "<Esc>");
    assert!(editor.picker().is_none());
    assert!(
        question(&editor).is_some_and(|q| q.starts_with("/home/me/app has 3")),
        "{:?}",
        question(&editor)
    );
    // An index the list never had starts nothing.
    let _ = keys(&mut editor, "<Esc>");
    editor.devcontainer.offer(Found {
        project: *three_configs(),
        dir: path(APP),
    });
    editor.prompt = None;
    let before = editor.devcontainer.state.clone();
    editor.devcontainer_config_picked(3);
    assert_eq!(editor.devcontainer.state, before);
}

#[test]
fn ctrl_q_in_the_configuration_list_keeps_the_quickfix_list() {
    let mut editor = offered_with(config(), three_configs());
    let _ = keys(&mut editor, "s");
    let effects = keys(&mut editor, "<C-q>");
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::PickerExport { .. })),
        "{effects:?}"
    );
    assert_eq!(
        message(&editor),
        "guru: these results are not places in files"
    );
    assert!(editor.picker().is_some());
    assert!(editor.quickfix.current().is_none());
}

// -------------------------------------------------------------------------------------------
// Connecting (§4.3 step 4, §5.5).
// -------------------------------------------------------------------------------------------

/// The offer answered with "Start devcontainer" in a trusted folder.
fn starting(project: Box<DevcontainerProject>, dir: &str) -> Editor {
    let (mut editor, _) = started(
        EditorConfig {
            cwd: Some(path(dir)),
            ..config()
        },
        Startup::default(),
    );
    let _ = state_loaded(&mut editor, vec![decision(APP, TrustDecision::Trusted)]);
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, dir, project);
    let effects = keys(&mut editor, "s");
    assert_eq!(container_ups(&effects).len(), 1, "{effects:?}");
    editor
}

#[test]
fn a_started_devcontainer_opens_in_the_startup_tab_page() {
    let mut editor = starting(one_config(), APP);
    let effects = container_up_done(&mut editor, Some("/workspaces/app"));
    assert_eq!(editor.tab_count(), 1);
    assert_eq!(checked_dirs(&effects), [container("/workspaces/app")]);
    assert_eq!(editor.current_dir(), Some(&container("/workspaces/app")));
    assert_eq!(message(&editor), "container://c0ffee/workspaces/app");
    assert!(editor.devcontainer.is_idle());
    assert!(!asks(&editor));
}

#[test]
fn a_started_devcontainer_opens_a_new_tab_page_when_files_are_open() {
    let mut editor = starting(one_config(), APP);
    let _ = keys(&mut editor, ":e /home/me/app/main.rs<CR>");
    let effects = container_up_done(&mut editor, Some("/workspaces/app"));
    assert_eq!(editor.tab_count(), 2);
    assert_eq!(checked_dirs(&effects), [container("/workspaces/app")]);
    // A split window also keeps the tab page.
    let mut editor = starting(one_config(), APP);
    let _ = keys(&mut editor, "<C-w>s");
    let _ = container_up_done(&mut editor, Some("/workspaces/app"));
    assert_eq!(editor.tab_count(), 2);
}

#[test]
fn edits_made_during_a_start_keep_their_tab_page() {
    let mut editor = starting(one_config(), APP);
    let _ = keys(&mut editor, "inotes<Esc>");
    let _ = container_up_done(&mut editor, Some("/workspaces/app"));
    assert_eq!(editor.tab_count(), 2);
    // Edits undone still leave history.
    let mut editor = starting(one_config(), APP);
    let _ = keys(&mut editor, "inotes<Esc>u");
    let _ = container_up_done(&mut editor, Some("/workspaces/app"));
    assert_eq!(editor.tab_count(), 2);
}

#[test]
fn a_started_devcontainer_opens_at_the_working_subdirectory() {
    let project = project_from(
        "/home/me/app/crates/core",
        &[(".devcontainer/devcontainer.json", None)],
    );
    let mut editor = starting(project, "/home/me/app/crates/core");
    let effects = container_up_done(&mut editor, Some("/workspaces/app"));
    assert_eq!(
        checked_dirs(&effects),
        [container("/workspaces/app/crates/core")]
    );
}

#[test]
fn a_missing_subdirectory_opens_the_workspace() {
    let project = project_from(
        "/home/me/app/crates/core",
        &[(".devcontainer/devcontainer.json", None)],
    );
    let mut editor = starting(project, "/home/me/app/crates/core");
    let _ = container_up_done(&mut editor, Some("/workspaces/app"));
    let effects = editor.handle(Event::Service(ServiceMessage::DirectoryChecked {
        location: container("/workspaces/app/crates/core"),
        check: DirectoryCheck::Missing,
    }));
    assert_eq!(editor.current_dir(), Some(&container("/workspaces/app")));
    assert_eq!(checked_dirs(&effects), [container("/workspaces/app")]);
    assert!(
        message(&editor).contains("the workspace folder opened"),
        "{}",
        message(&editor)
    );
    // The workspace folder is checked as any other; it exists.
    let _ = editor.handle(Event::Service(ServiceMessage::DirectoryChecked {
        location: container("/workspaces/app"),
        check: DirectoryCheck::Directory(path("/workspaces/app")),
    }));
    assert_eq!(editor.current_dir(), Some(&container("/workspaces/app")));
    assert!(editor.devcontainer.opened.is_none());
}

#[test]
fn a_workspace_that_is_not_absolute_opens_the_container_default() {
    for workspace in [None, Some("workspaces/app"), Some("")] {
        let mut editor = starting(one_config(), APP);
        let effects = container_up_done(&mut editor, workspace);
        let env: EnvId = "container://c0ffee".parse().expect("a container id");
        // The default directory is known once the container has connected.
        assert_eq!(
            remote_commands(&effects),
            [RemoteCommand::Connect(env)],
            "{workspace:?}"
        );
        assert!(editor.devcontainer.opened.is_none());
    }
}

#[test]
fn a_failed_start_shows_the_log() {
    let mut editor = starting(one_config(), APP);
    let _ = remote(
        &mut editor,
        RemoteEvent::ContainerUpLog("pulling the image\n".to_owned()),
    );
    let _ = remote(
        &mut editor,
        RemoteEvent::ContainerUpDone(Err("exit status 1".to_owned())),
    );
    let output: Vec<String> = editor
        .output()
        .expect("the output window")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        output,
        [
            "pulling the image",
            "guru: :Container up failed: exit status 1",
            ":Container detect offers again",
        ]
    );
    assert!(editor.devcontainer.is_idle());
    // The question does not return.
    let _ = keys(&mut editor, "q");
    assert!(!asks(&editor));
}

#[test]
fn a_late_detection_answer_is_ignored() {
    let mut editor = offered();
    let _ = keys(&mut editor, "d");
    // An answer for a search that is not running, or from another directory.
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let mut editor = detecting();
    let _ = found(&mut editor, "/elsewhere", one_config());
    assert!(!asks(&editor));
    assert_eq!(
        editor.devcontainer.state,
        OfferState::Detecting { dir: path(APP) }
    );
}

// -------------------------------------------------------------------------------------------
// `:Container detect` (§4.5).
// -------------------------------------------------------------------------------------------

#[test]
fn container_detect_offers_on_demand() {
    // It ignores the setting, the arguments, and running inside a container.
    let (mut editor, effects) = started(with_detect(DetectMode::Never, true), file_startup());
    read_first_file(&mut editor, &effects);
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let effects = keys(&mut editor, ":Container detect<CR>");
    assert_eq!(finds(&effects), Some(path(APP)));
    // Asking again while it runs.
    let effects = keys(&mut editor, ":Container detect<CR>");
    assert_eq!(finds(&effects), None);
    assert_eq!(message(&editor), QUESTION_OPEN);
    let _ = found(&mut editor, APP, one_config());
    assert!(asks(&editor));
    let _ = keys(&mut editor, "d");
    // Nothing found.
    let _ = keys(&mut editor, ":Container detect<CR>");
    let _ = editor.handle(Event::Service(ServiceMessage::DevcontainerFound {
        dir: path(APP),
        result: Ok(None),
    }));
    assert_eq!(
        message(&editor),
        "guru: no devcontainer configuration in /home/me/app or above"
    );
    // A remote working directory.
    let _ = keys(&mut editor, ":tcd container://web/srv<CR>");
    let effects = keys(&mut editor, ":Container detect<CR>");
    assert_eq!(finds(&effects), None);
    assert_eq!(
        message(&editor),
        "guru: :Container detect looks in local folders"
    );
    // A typo in the subcommand's arguments.
    let _ = keys(&mut editor, ":Container detect now<CR>");
    assert_eq!(
        message(&editor),
        "guru: :Container detect now: use attach [name], detect, or up [config]"
    );
}

#[test]
fn container_detect_completes() {
    let mut editor = detecting();
    let _ = keys(&mut editor, ":Container de<Tab>");
    assert_eq!(editor.command_line(), "Container detect");
}

#[test]
fn a_discovery_error_is_shown_for_container_detect() {
    let mut editor = detecting();
    let _ = editor.handle(Event::Service(ServiceMessage::DevcontainerFound {
        dir: path(APP),
        result: Err("the file service is busy".to_owned()),
    }));
    assert_eq!(
        message(&editor),
        "guru: could not look for a devcontainer configuration: the file service is busy"
    );
    assert!(editor.devcontainer.is_idle());
    // The automatic offer only logs it.
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = editor.handle(Event::Service(ServiceMessage::DevcontainerFound {
        dir: path(APP),
        result: Err("could not stat \"/home/me\": permission denied".to_owned()),
    }));
    assert_eq!(message(&editor), "");
    assert!(editor.devcontainer.is_idle());
}

#[test]
fn container_up_and_detect_do_not_run_together() {
    // `:Container up` first: `:Container detect` waits for it, while it waits for the trust
    // question and while it runs.
    let (mut editor, _) = started(with_detect(DetectMode::Never, false), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = keys(&mut editor, ":Container up<CR>");
    assert!(editor.prompt().is_some());
    editor.prompt = None;
    let effects = keys(&mut editor, ":Container detect<CR>");
    assert_eq!(finds(&effects), None);
    assert_eq!(
        message(&editor),
        "guru: :Container up is waiting for the trust question"
    );
    let (mut editor, _) = started(with_detect(DetectMode::Never, false), Startup::default());
    let _ = state_loaded(&mut editor, vec![decision(APP, TrustDecision::Trusted)]);
    let _ = no_project_config(&mut editor);
    let effects = keys(&mut editor, ":Container up<CR>");
    assert_eq!(container_ups(&effects).len(), 1);
    let effects = keys(&mut editor, ":Container detect<CR>");
    assert_eq!(finds(&effects), None);
    assert_eq!(message(&editor), "guru: :Container up is already running");
    // `:Container detect` first: `:Container up` waits for the question.
    let mut editor = detecting();
    let effects = keys(&mut editor, ":Container up<CR>");
    assert!(container_ups(&effects).is_empty());
    assert_eq!(message(&editor), QUESTION_OPEN);
    // An automatic offer not yet asked gives way to `:Container up`.
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, vec![decision(APP, TrustDecision::Trusted)]);
    let effects = keys(&mut editor, ":Container up<CR>");
    assert_eq!(container_ups(&effects), [(path(APP), None)]);
    assert!(editor.devcontainer.is_idle());
}

#[test]
fn a_name_with_line_breaks_stays_on_one_line() {
    let editor = offered_with(
        config(),
        project(&[(
            ".devcontainer/devcontainer.json",
            Some("App\nStart devcontainer? [Y]es\u{1b}[2J"),
        )]),
    );
    let question = question(&editor).expect("the question");
    assert_eq!(
        question,
        "/home/me/app has a devcontainer configuration: .devcontainer/devcontainer.json \
         (\"App^JStart devcontainer? [Y]es^[[2J\")\n[D]o nothing, (S)tart devcontainer: "
    );
    // Folder names too.
    let editor = offered_with(
        config(),
        project(&[
            (".devcontainer/a\nb/devcontainer.json", None),
            (".devcontainer.json", None),
        ]),
    );
    let question = tests_question(&editor).expect("the question");
    assert_eq!(question.lines().count(), 2, "{question}");
    assert!(question.contains("a^Jb"), "{question}");
}

#[test]
fn the_offer_holds_a_project_in_every_state_but_idle_and_detecting() {
    let mut offer = DevcontainerOffer::new(DetectMode::Auto, false);
    // A step with a project, asked for without one, is refused (and logged).
    offer.advance(OfferState::Asking);
    assert_eq!(offer.state, OfferState::Idle);
    offer.detect(path(APP), Origin::Auto);
    offer.advance(OfferState::Starting);
    assert_eq!(offer.state, OfferState::Detecting { dir: path(APP) });
    offer.offer(Found {
        project: *one_config(),
        dir: path(APP),
    });
    offer.advance(OfferState::Idle);
    assert_eq!(offer.state, OfferState::Offered { note: None });
    offer.advance(OfferState::Starting);
    assert_eq!(offer.state, OfferState::Starting);
    offer.idle();
    assert!(offer.found.is_none());
}

// -------------------------------------------------------------------------------------------
// Review fixes (code review of feature-devcontainer-detection).
// -------------------------------------------------------------------------------------------

/// Gives the editor an event that changes nothing, so that it looks again at what waits.
fn poke(editor: &mut Editor) -> Vec<Effect> {
    editor.handle(Event::Terminal(TerminalEvent::Resize {
        width: 80,
        height: 24,
    }))
}

#[test]
fn the_offer_waits_for_typed_keys_not_yet_run() {
    // Review M-1: typed keys left in the typeahead when a slice of it ran out of time are
    // keys typed before the question, as much as macro keys are.
    let mut editor = detecting();
    editor.typeahead.push_typed(KeyInput::char('l'));
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = editor.handle(Event::Timer(TYPEAHEAD_TIMER));
    assert!(editor.typeahead.is_empty());
    assert!(asks(&editor));
    // The automatic offer: the key ran, so the offer is a message.
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    editor.typeahead.push_typed(KeyInput::char('l'));
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = editor.handle(Event::Timer(TYPEAHEAD_TIMER));
    assert!(!asks(&editor));
    assert!(message(&editor).contains(":Container detect offers to start it"));
}

#[test]
fn the_offer_waits_for_a_command_under_way() {
    // Review M-1: a `:g`, `:normal`, or `:cdo` that waits stays in Normal mode.
    let mut editor = detecting();
    editor.normal_depth = 1;
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    editor.normal_depth = 0;
    let _ = poke(&mut editor);
    assert!(asks(&editor));
}

#[test]
fn the_offer_waits_for_agent_questions() {
    // Review M-1: agent questions come first, whatever order the editor looks in.
    use super::super::agent::Question;
    use crate::core::agent::protocol::{Place, RequestId, SessionId};
    let mut editor = detecting();
    editor.agents.questions.push_back(Question::Read {
        session: SessionId(1),
        id: RequestId::Number(1),
        path: path("/home/me/app/README.md"),
        place: Place::Inside,
        line: None,
        limit: None,
    });
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    // The question of a session that is gone is dropped; then the offer asks.
    assert!(!editor.agent_questions_waiting());
    let _ = poke(&mut editor);
    assert!(asks(&editor));
}

#[test]
fn the_offer_waits_for_trust_to_show_a_changed_configuration() {
    // Review M-1: `:Trust` waits for the approved copy of a changed project configuration
    // before it shows the changes and asks; the offer does not ask in between.
    let (mut editor, _) = started(with_detect(DetectMode::Never, false), Startup::default());
    let mut approved = decision(APP, TrustDecision::Trusted);
    approved.config_hash = Some("old".to_owned());
    let _ = state_loaded(&mut editor, vec![approved]);
    let project = crate::core::trust::ProjectConfigFile {
        root: path(APP),
        path: path("/home/me/app/.guru/config.toml"),
        text: "[editor]\n".to_owned(),
        hash: "new".to_owned(),
        commands: Vec::new(),
    };
    let _ = editor.handle(Event::Service(ServiceMessage::ProjectConfigFound(Some(
        Box::new(project),
    ))));
    let _ = keys(&mut editor, ":Container detect<CR>");
    let effects = keys(&mut editor, ":Trust<CR>");
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::ReadApprovedConfig { .. })),
        "{effects:?}"
    );
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    let _ = editor.handle(Event::Service(ServiceMessage::ApprovedConfigRead {
        hash: "old".to_owned(),
        result: Ok(Text::from("[editor]\nnumber = true\n")),
    }));
    assert!(!asks(&editor));
    assert!(
        editor
            .prompt()
            .is_some_and(|p| p.message.starts_with("Trust the project")),
        "{:?}",
        editor.prompt()
    );
}

#[test]
fn the_message_waits_for_an_open_view() {
    // Review M-1: the automatic offer, turned into a message, does not replace the pager.
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = keys(&mut editor, ":set all<CR>");
    assert!(editor.output.is_some());
    let _ = found(&mut editor, APP, one_config());
    assert!(!asks(&editor));
    assert!(matches!(
        editor.devcontainer.state,
        OfferState::Offered { .. }
    ));
    assert!(!message(&editor).contains("devcontainer"));
    let _ = keys(&mut editor, "q");
    assert!(editor.output.is_none());
    assert!(!asks(&editor));
    assert!(message(&editor).contains(":Container detect offers to start it"));
    assert!(editor.devcontainer.is_idle());
}

#[test]
fn keys_held_while_a_file_is_read_count_as_typed() {
    // Review M-1: keys typed while the window's file is read wait; an interrupt drops them,
    // but they were typed.
    for typed in ["x<C-c>", "<C-c>"] {
        let (mut editor, effects) = started(with_detect(DetectMode::Always, false), file_startup());
        let _ = state_loaded(&mut editor, Vec::new());
        let _ = no_project_config(&mut editor);
        assert!(editor.holds_input());
        let _ = keys(&mut editor, typed);
        assert!(editor.devcontainer.typed, "{typed}");
        read_first_file(&mut editor, &effects);
        let _ = found(&mut editor, APP, one_config());
        assert!(!asks(&editor), "{typed}");
        assert!(
            message(&editor).contains(":Container detect offers to start it"),
            "{typed}: {}",
            message(&editor)
        );
    }
    // A paste, too.
    let (mut editor, _) = started(with_detect(DetectMode::Always, false), file_startup());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = editor.handle(Event::Terminal(TerminalEvent::Paste("text".to_owned())));
    assert!(editor.devcontainer.typed);
}

#[test]
fn trust_without_an_argument_asks_about_the_devcontainer_root() {
    // Review M-3: from a folder below the project's root, or through a link, `:Trust` asks
    // about the root, which starting the devcontainer needs trusted.
    for (dir, project) in [
        (
            "/home/me/app/src",
            project_from(
                "/home/me/app/src",
                &[(".devcontainer/devcontainer.json", None)],
            ),
        ),
        ("/home/me/link", one_config()),
    ] {
        let (mut editor, _) = started(
            EditorConfig {
                cwd: Some(path(dir)),
                ..config()
            },
            Startup::default(),
        );
        let _ = state_loaded(&mut editor, Vec::new());
        let _ = no_project_config(&mut editor);
        let _ = found(&mut editor, dir, project);
        let _ = keys(&mut editor, "d");
        assert!(editor.devcontainer.is_idle(), "{dir}");
        let _ = keys(&mut editor, ":Trust<CR>");
        assert!(
            editor
                .prompt()
                .is_some_and(|p| p.message.starts_with("Trust the project /home/me/app?")),
            "{dir}: {:?}",
            editor.prompt()
        );
    }
    // Elsewhere, `:Trust` asks about the working directory, as before.
    let (mut editor, _) = started(config(), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, APP, one_config());
    let _ = keys(&mut editor, "d:cd /srv<CR>:Trust<CR>");
    assert!(
        editor
            .prompt()
            .is_some_and(|p| p.message.starts_with("Trust the project /srv?")),
        "{:?}",
        editor.prompt()
    );
}

/// Answers "Start devcontainer" again with `:Container detect` from `dir`, whose discovery
/// finds `project`; returns the effects of the answer.
fn start_again(editor: &mut Editor, dir: &str, project: Box<DevcontainerProject>) -> Vec<Effect> {
    let _ = keys(editor, ":Container detect<CR>");
    let _ = found(editor, dir, project);
    assert!(asks(editor), "{:?}", editor.prompt());
    keys(editor, "s")
}

#[test]
fn the_trust_note_leads_to_a_start() {
    // Review M-3: whatever decision holds the start back, the command the note names takes
    // it back, and the next start runs.
    let sub = || {
        project_from(
            "/home/me/app/src",
            &[(".devcontainer/devcontainer.json", None)],
        )
    };
    // "Not now" for the root, from a folder below it: `:Trust` alone asks about the root.
    let (mut editor, _) = started(
        EditorConfig {
            cwd: Some(path("/home/me/app/src")),
            ..config()
        },
        Startup::default(),
    );
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = found(&mut editor, "/home/me/app/src", sub());
    let _ = keys(&mut editor, "sn");
    assert!(
        question(&editor).is_some_and(|q| q.starts_with(&trust_note(&path(APP)))),
        "{:?}",
        question(&editor)
    );
    let _ = keys(&mut editor, "d:Trust<CR>t");
    let effects = start_again(&mut editor, "/home/me/app/src", sub());
    assert_eq!(container_ups(&effects).len(), 1, "{effects:?}");
    // "Don't trust" kept under the name of a link to the root: the note names the link.
    let (mut editor, _) = started(
        EditorConfig {
            cwd: Some(path("/home/me/link")),
            ..config()
        },
        Startup::default(),
    );
    let _ = state_loaded(
        &mut editor,
        vec![
            decision(APP, TrustDecision::Trusted),
            decision("/home/me/link", TrustDecision::Untrusted),
        ],
    );
    let _ = no_project_config(&mut editor);
    let effects = start_again(&mut editor, "/home/me/link", one_config());
    assert!(container_ups(&effects).is_empty(), "{effects:?}");
    let note = trust_note(&path("/home/me/link"));
    assert!(question(&editor).is_some_and(|q| q.starts_with(&note)));
    let _ = keys(&mut editor, "d:Trust /home/me/link<CR>t");
    let effects = start_again(&mut editor, "/home/me/link", one_config());
    assert_eq!(container_ups(&effects).len(), 1, "{effects:?}");
    // "Not now" for a folder above the root, which the root's own decision cannot overrule:
    // the note names that folder.
    let (mut editor, _) = started(with_detect(DetectMode::Never, false), Startup::default());
    let _ = state_loaded(&mut editor, Vec::new());
    let _ = no_project_config(&mut editor);
    let _ = keys(&mut editor, ":Trust /home/me<CR>n");
    let effects = start_again(&mut editor, APP, one_config());
    assert!(container_ups(&effects).is_empty(), "{effects:?}");
    assert!(
        question(&editor).is_some_and(|q| q.starts_with(&trust_note(&path("/home/me")))),
        "{:?}",
        question(&editor)
    );
    let _ = keys(&mut editor, "d:Trust /home/me<CR>t");
    let effects = start_again(&mut editor, APP, one_config());
    assert_eq!(container_ups(&effects).len(), 1, "{effects:?}");
}

#[test]
fn a_tab_page_with_a_directory_of_its_own_is_not_reused() {
    // Review L-1: `:tcd` or `:lcd` during the start makes the startup tab page the user's.
    for command in [":tcd /home/me<CR>", ":lcd /home/me<CR>"] {
        let mut editor = starting(one_config(), APP);
        let _ = keys(&mut editor, command);
        let _ = container_up_done(&mut editor, Some("/workspaces/app"));
        assert_eq!(editor.tab_count(), 2, "{command}");
        assert_eq!(
            editor.current_dir(),
            Some(&container("/workspaces/app")),
            "{command}"
        );
        let _ = keys(&mut editor, "gT");
        assert_eq!(
            editor.current_dir(),
            Some(&Location::local(path("/home/me"))),
            "{command}"
        );
    }
}
