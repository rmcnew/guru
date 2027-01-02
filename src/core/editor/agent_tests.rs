//! The agent pane against scripted ACP service events (plan M8.2–M8.4): sessions and the
//! pane, prompts, the questions of agents, reads, writes and their saves, commands, review,
//! accept, and reject.

use std::sync::Arc;

use super::Editor;
use super::tests::{classify, files_config, keys, message_text};
use crate::core::agent::config::{AgentOverride, AgentsConfig, ReviewPolicy};
use crate::core::agent::gateway::{Gateway, GatewaysConfig};
use crate::core::agent::placement::{Acknowledged, AgentHost, Finding, Namespace};
use crate::core::agent::protocol::{
    AgentCommand, AgentEvent, AgentInfo, AuthMethod, PermissionKind, PermissionOption, Place,
    PromptBlock, Reply, RequestId, SessionId, SessionUpdate, StopReason, ToolCallPatch, ToolKind,
};
use crate::core::buffer::{BufferId, BufferKind, FileMetadata, Fingerprint, LoadState};
use crate::core::clock::ManualClock;
use crate::core::editor::{EditorConfig, Mode};
use crate::core::event::{
    Effect, Event, LoadFailure, LoadFailureKind, LoadedFile, ServiceMessage, WriteRequest,
    WrittenFile,
};
use crate::core::location::{EnvId, EnvPath, Location};
use crate::core::picker::{
    PickTarget, PickedItem, PickerFeed, PickerItem, PickerResults, PickerSource,
};
use crate::core::text::Text;
use crate::core::tree::TreeOperation;

const S: SessionId = SessionId(1);

fn path(p: &str) -> EnvPath {
    EnvPath::new(p).expect("absolute")
}

/// The container the tests' agents run in (agents never run locally).
fn test_env() -> EnvId {
    "container://test".parse().expect("an environment id")
}

/// [`test_env`], as an agent's host.
fn test_host() -> AgentHost {
    AgentHost::try_from(test_env()).expect("an agent host")
}

/// A file in [`test_env`].
fn located(p: &str) -> Location {
    Location::new(test_env(), path(p))
}

/// An editor whose working directory is `/test` in [`test_env`].
fn editor_with(overrides: AgentOverride) -> Editor {
    let mut editor = Editor::new(config(overrides), Arc::new(ManualClock::default()));
    keys(&mut editor, ":cd container://test/test<CR>");
    editor
}

fn config(overrides: AgentOverride) -> EditorConfig {
    EditorConfig {
        agents: AgentsConfig::new(
            &[AgentOverride {
                name: "claude".into(),
                ..overrides
            }],
            &GatewaysConfig::new(),
        ),
        ..files_config()
    }
}

fn agent_commands(effects: &[Effect]) -> Vec<AgentCommand> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Agent(c) => Some((**c).clone()),
            _ => None,
        })
        .collect()
}

fn replies(effects: &[Effect]) -> Vec<(RequestId, Reply)> {
    agent_commands(effects)
        .into_iter()
        .filter_map(|c| match c {
            AgentCommand::Reply { id, reply, .. } => Some((id, reply)),
            _ => None,
        })
        .collect()
}

fn send(editor: &mut Editor, event: AgentEvent) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::Agent(Box::new(event))))
}

fn loaded(text: &str) -> LoadedFile {
    LoadedFile {
        text: Text::from(text),
        metadata: FileMetadata {
            end_of_line: true,
            fingerprint: Some(fingerprint(1)),
            ..FileMetadata::default()
        },
        bytes: u64::try_from(text.len()).unwrap_or(0),
    }
}

fn fingerprint(n: u8) -> Fingerprint {
    Fingerprint {
        size: u64::from(n),
        modified: Some(i128::from(n)),
        hash: Some([n; 32]),
    }
}

/// Answers the reads `effects` ask for: `/test/a.rs` holds `one\ntwo\n`, other files do not
/// exist. Returns the other effects.
fn answer_loads(editor: &mut Editor, effects: Vec<Effect>) -> Vec<Effect> {
    answer_loads_with(editor, effects, &loaded("one\ntwo"))
}

/// Answers the reads `effects` ask for: `/test/a.rs` holds `a`, other files do not exist.
/// Returns the other effects.
fn answer_loads_with(editor: &mut Editor, effects: Vec<Effect>, a: &LoadedFile) -> Vec<Effect> {
    let mut out = Vec::new();
    let mut pending = effects;
    while !pending.is_empty() {
        let mut next = Vec::new();
        for effect in pending {
            let Effect::LoadFile {
                buffer, location, ..
            } = effect
            else {
                out.push(effect);
                continue;
            };
            classify(editor, buffer);
            let result = if location.path == path("/test/a.rs") {
                // The file service gives the text without its final line break.
                Ok(a.clone())
            } else {
                Err(LoadFailure {
                    kind: LoadFailureKind::NotFound,
                    detail: "no such file".into(),
                })
            };
            next.extend(editor.handle(Event::Service(ServiceMessage::FileLoaded {
                buffer,
                result,
            })));
        }
        pending = next;
    }
    out
}

/// The writes `effects` ask for.
fn writes(effects: &[Effect]) -> Vec<WriteRequest> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::WriteFile(request) => Some((**request).clone()),
            _ => None,
        })
        .collect()
}

/// Answers a write as the file service would when it succeeds.
fn written(editor: &mut Editor, request: &WriteRequest) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::FileWritten {
        buffer: request.buffer,
        revision: request.revision,
        location: request.location.clone(),
        result: Ok(WrittenFile {
            fingerprint: fingerprint(2),
            bytes: u64::try_from(request.text.len_bytes()).unwrap_or(0),
            created: false,
            read_only: false,
        }),
    }))
}

/// An editor on `/test/a.rs` with session 1 of the default agent started and its pane open.
fn ready_with(overrides: AgentOverride) -> Editor {
    ready_on(overrides, &loaded("one\ntwo"))
}

/// [`ready_with`], with `/test/a.rs` read as `a`.
fn ready_on(overrides: AgentOverride, a: &LoadedFile) -> Editor {
    let mut editor = editor_with(overrides);
    let effects = editor.open(vec![located("/test/a.rs")]);
    answer_loads_with(&mut editor, effects, a);
    let effects = keys(&mut editor, ":Agent new claude<CR>");
    let start = agent_commands(&effects);
    assert!(
        matches!(start.as_slice(), [AgentCommand::Start { session: S, .. }]),
        "{start:?}"
    );
    send(
        &mut editor,
        AgentEvent::Started {
            session: S,
            info: Box::new(AgentInfo {
                name: Some("Fake 1.0".into()),
                session_id: "s-1".into(),
                ..AgentInfo::default()
            }),
        },
    );
    editor
}

fn ready() -> Editor {
    ready_with(AgentOverride::default())
}

fn transcript(editor: &Editor) -> String {
    editor
        .buffers()
        .find(|b| b.kind() == BufferKind::AgentTranscript)
        .map(|b| b.text().contents())
        .unwrap_or_default()
}

fn buffer_text(editor: &Editor, file: &str) -> String {
    let location = located(file);
    editor
        .buffers()
        .find(|b| b.location() == Some(&location))
        .map(|b| b.text().contents())
        .unwrap_or_default()
}

fn choices(editor: &Editor) -> Vec<String> {
    editor
        .prompt()
        .map(|p| p.choices.iter().map(|c| c.label.clone()).collect())
        .unwrap_or_default()
}

/// Types a prompt in the prompt window and sends it: turn 1 runs.
fn send_prompt(editor: &mut Editor, text: &str) -> Vec<Effect> {
    keys(editor, &format!("i{text}<Esc><CR>"))
}

fn request(
    editor: &mut Editor,
    id: i64,
    request: crate::core::agent::protocol::AgentRequest,
) -> Vec<Effect> {
    send(
        editor,
        AgentEvent::Request {
            session: S,
            id: RequestId::Number(id),
            request: Box::new(request),
        },
    )
}

fn write_request(
    file: &str,
    place: Place,
    content: &str,
) -> crate::core::agent::protocol::AgentRequest {
    crate::core::agent::protocol::AgentRequest::WriteFile {
        path: path(file),
        place,
        content: content.into(),
    }
}

fn end_turn(editor: &mut Editor, turn: u64) -> Vec<Effect> {
    send(
        editor,
        AgentEvent::TurnEnded {
            session: S,
            turn,
            result: Ok(StopReason::EndTurn),
        },
    )
}

// -------------------------------------------------------------------------------------------
// Sessions and the pane.
// -------------------------------------------------------------------------------------------

#[test]
fn agent_new_without_a_name_starts_nothing_and_lists_the_agents() {
    // Plan more-agents D1: there is no default agent.
    let mut editor = editor_with(AgentOverride::default());
    let windows = editor.window_ids().len();
    let buffers = editor.buffers().count();
    let effects = keys(&mut editor, ":Agent new<CR>");
    assert!(agent_commands(&effects).is_empty());
    assert_eq!(
        message_text(&editor),
        format!(
            "guru: :Agent new needs an agent: {}",
            editor.agents.config.names().join(", ")
        )
    );
    assert!(
        message_text(&editor).starts_with("guru: :Agent new needs an agent: antigravity, claude")
    );
    assert_eq!(editor.window_ids().len(), windows);
    assert_eq!(editor.buffers().count(), buffers);
    assert!(editor.agents.sessions.is_empty());
}

#[test]
fn agent_new_without_a_name_starts_nothing_with_a_session_shown() {
    // The session shown no longer decides the agent.
    let mut editor = ready();
    let effects = keys(&mut editor, ":Agent new<CR>");
    assert!(agent_commands(&effects).is_empty());
    assert!(message_text(&editor).starts_with("guru: :Agent new needs an agent: "));
    assert_eq!(editor.agents.sessions.len(), 1);
}

/// The items of the picker `effects` open.
fn picker_items(effects: &[Effect]) -> Vec<PickerItem> {
    effects
        .iter()
        .find_map(|e| match e {
            Effect::PickerOpen {
                feed: PickerFeed::Items(items),
                ..
            } => Some(items.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Gives the open picker `items` as its results, the first selected.
fn publish(editor: &mut Editor, items: Vec<PickerItem>) {
    let id = editor.picker().map(|p| p.id()).expect("a picker");
    let total = u32::try_from(items.len()).unwrap_or(u32::MAX);
    let _ = editor.handle(Event::Service(ServiceMessage::PickerResults(Box::new(
        PickerResults {
            id,
            items: items
                .into_iter()
                .map(|item| PickedItem {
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
fn agent_toggle_and_the_agent_keys_without_a_session_open_the_picker_of_agents() {
    for command in [
        ":Agent toggle<CR>",
        ":Agent<CR>",
        ":Agent agents<CR>",
        "\\an",
        "\\aa",
    ] {
        let mut editor = editor_with(AgentOverride::default());
        let effects = keys(&mut editor, command);
        assert!(agent_commands(&effects).is_empty(), "{command}");
        assert_eq!(
            editor.picker().map(|p| p.source()),
            Some(PickerSource::Agents),
            "{command}"
        );
        let items = picker_items(&effects);
        let names: Vec<String> = items
            .iter()
            .map(|i| match &i.target {
                PickTarget::Agent(name) => name.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(names, editor.agents.config.names(), "{command}");
        assert!(
            items
                .iter()
                .any(|i| i.text.starts_with("claude ") && i.text.contains("claude-agent-acp")),
            "{items:?}"
        );
        assert!(editor.agents.sessions.is_empty(), "{command}");
    }
}

#[test]
fn picking_an_agent_starts_it() {
    let mut editor = editor_with(AgentOverride::default());
    let effects = keys(&mut editor, "\\an");
    let items = picker_items(&effects);
    let antigravity = items
        .into_iter()
        .filter(|i| i.target == PickTarget::Agent("antigravity".into()))
        .collect();
    publish(&mut editor, antigravity);
    let effects = keys(&mut editor, "<CR>");
    assert!(editor.picker().is_none());
    match agent_commands(&effects).as_slice() {
        [AgentCommand::Start { session, start }] => {
            assert_eq!(*session, S);
            assert_eq!(start.config.name, "antigravity");
            assert_eq!(start.root, path("/test"));
        }
        other => panic!("expected a start, got {other:?}"),
    }
}

#[test]
fn the_picker_of_agents_shows_names_and_commands_visibly() {
    let mut editor = Editor::new(
        EditorConfig {
            agents: AgentsConfig::new(
                &[AgentOverride {
                    name: "evil".into(),
                    command: Some("ag\u{1b}[2Jent".into()),
                    ..AgentOverride::default()
                }],
                &GatewaysConfig::new(),
            ),
            ..files_config()
        },
        Arc::new(ManualClock::default()),
    );
    keys(&mut editor, ":cd container://test/test<CR>");
    let effects = keys(&mut editor, ":Agent agents<CR>");
    let items = picker_items(&effects);
    let evil = items
        .iter()
        .find(|i| i.target == PickTarget::Agent("evil".into()))
        .expect("the agent");
    assert!(!evil.text.contains('\u{1b}'), "{:?}", evil.text);
    assert!(evil.text.contains("ag^[[2Jent"), "{:?}", evil.text);
}

#[test]
fn an_agent_whose_gateway_has_no_key_starts_nothing_and_says_so() {
    let mut editor = editor_with(AgentOverride::default());
    let buffers = editor.buffers().count();
    let effects = keys(&mut editor, ":Agent new openrouter<CR>");
    assert!(agent_commands(&effects).is_empty());
    assert_eq!(
        message_text(&editor),
        "guru: agent openrouter needs api_key in [gateways.openrouter]"
    );
    assert_eq!(editor.buffers().count(), buffers);
    assert!(editor.agents.sessions.is_empty());
    // The picker says so before the agent is chosen.
    let effects = keys(&mut editor, ":Agent agents<CR>");
    let items = picker_items(&effects);
    let openrouter = items
        .iter()
        .find(|i| i.target == PickTarget::Agent("openrouter".into()))
        .expect("the preset");
    assert!(
        openrouter
            .text
            .ends_with("claude-agent-acp via OpenRouter (needs api_key)"),
        "{:?}",
        openrouter.text
    );
}

#[test]
fn a_key_set_by_config_reload_lets_the_gateways_agent_start() {
    let mut editor = editor_with(AgentOverride::default());
    keys(&mut editor, ":Agent new openrouter<CR>");
    assert!(editor.agents.sessions.is_empty());
    // `[gateways.openrouter] api_key = "sk-or-v1-secret"`, as the configuration service
    // builds it (the layer rules keep it out of the core).
    let gateways = GatewaysConfig::new().with_key(Gateway::OpenRouter, "sk-or-v1-secret");
    let update = crate::core::event::ConfigUpdate {
        options: Vec::new(),
        leader: crate::core::keymap::KeyInput::char('\\'),
        mappings: Vec::new(),
        presentation: Default::default(),
        quickfix: Default::default(),
        lsp: Default::default(),
        agents: AgentsConfig::new(&[], &gateways),
        errors: Vec::new(),
    };
    let _ = editor.handle(Event::Service(ServiceMessage::ConfigLoaded(Box::new(
        update,
    ))));
    let effects = keys(&mut editor, ":Agent agents<CR>");
    let items = picker_items(&effects);
    assert!(
        items
            .iter()
            .any(|i| i.text.ends_with("claude-agent-acp via OpenRouter")),
        "{items:?}"
    );
    keys(&mut editor, "<Esc>");
    let effects = keys(&mut editor, ":Agent new openrouter<CR>");
    match agent_commands(&effects).as_slice() {
        [AgentCommand::Start { start, .. }] => {
            assert!(
                start
                    .config
                    .environment
                    .contains(&("ANTHROPIC_AUTH_TOKEN".into(), "sk-or-v1-secret".into()))
            );
        }
        other => panic!("expected a start, got {other:?}"),
    }
    // The key is in no message or transcript.
    assert!(!message_text(&editor).contains("sk-or"));
    assert!(!transcript(&editor).contains("sk-or"));
}

#[test]
fn agent_new_completes_agent_names() {
    let mut editor = editor_with(AgentOverride::default());
    keys(&mut editor, ":Agent new co<Tab>");
    assert_eq!(editor.command_line, "Agent new codex");
}

#[test]
fn agent_new_starts_the_named_agent_in_the_working_directory() {
    let mut editor = editor_with(AgentOverride::default());
    let effects = keys(&mut editor, ":Agent new claude<CR>");
    match agent_commands(&effects).as_slice() {
        [AgentCommand::Start { session, start }] => {
            assert_eq!(*session, S);
            assert_eq!(start.config.name, "claude");
            assert_eq!(start.env, test_host());
            assert_eq!(start.root, path("/test"));
            assert_eq!(start.resume, None);
        }
        other => panic!("expected a start, got {other:?}"),
    }
    // The pane opens on the right, the prompt below the transcript, and the prompt is
    // current.
    assert_eq!(editor.window_ids().len(), 3);
    assert_eq!(
        editor.current_buffer().map(|b| b.kind()),
        Some(BufferKind::AgentPrompt)
    );
    assert!(transcript(&editor).contains("starting claude"));
}

/// An editor whose working directory is the local `/test`.
fn local_editor() -> Editor {
    Editor::new(
        config(AgentOverride::default()),
        Arc::new(ManualClock::default()),
    )
}

#[test]
fn agent_new_in_a_local_directory_is_refused_and_starts_nothing() {
    // Plan agent-protection E1: agents never run in the local environment.
    let mut editor = local_editor();
    let windows = editor.window_ids().len();
    let buffers = editor.buffers().count();
    for command in [
        ":Agent agents<CR>",
        ":Agent toggle<CR>",
        "\\an",
        ":Agent new claude<CR>",
    ] {
        let effects = keys(&mut editor, command);
        assert!(agent_commands(&effects).is_empty(), "{command}");
        assert!(editor.picker().is_none(), "{command}");
        assert_eq!(
            message_text(&editor),
            "guru: agents run only in a devcontainer or on an SSH host: open the project with \
             :Container up or :Remote ssh",
            "{command}"
        );
        assert_eq!(editor.window_ids().len(), windows, "{command}");
        assert_eq!(editor.buffers().count(), buffers, "{command}");
        assert!(editor.agents.sessions.is_empty(), "{command}");
    }
    // Nothing was numbered: the first session that starts is session 1.
    keys(&mut editor, ":cd container://test/test<CR>");
    let effects = keys(&mut editor, ":Agent new claude<CR>");
    assert!(
        matches!(
            agent_commands(&effects).as_slice(),
            [AgentCommand::Start { session: S, .. }]
        ),
        "{effects:?}"
    );
}

#[test]
fn agent_new_in_a_local_directory_says_how_to_move_to_the_remote_file() {
    // The working directory decides where agents run (design D24), not the current buffer.
    let mut editor = local_editor();
    let effects = editor.open(vec![located("/test/src/a.rs")]);
    answer_loads(&mut editor, effects);
    let effects = keys(&mut editor, ":Agent new claude<CR>");
    assert!(agent_commands(&effects).is_empty());
    assert_eq!(
        message_text(&editor),
        "guru: the working directory is local (/test); :tcd container://test/test/src runs \
         agents in container://test"
    );
    assert!(editor.agents.sessions.is_empty());
}

#[test]
fn a_mistyped_agent_name_is_reported_before_the_local_refusal() {
    let mut editor = local_editor();
    keys(&mut editor, ":Agent new nobody<CR>");
    assert!(message_text(&editor).contains("no agent named nobody"));
}

#[test]
fn an_unknown_agent_is_an_error() {
    let mut editor = editor_with(AgentOverride::default());
    let effects = keys(&mut editor, ":Agent new nobody<CR>");
    assert!(agent_commands(&effects).is_empty());
    assert!(message_text(&editor).contains("no agent named nobody"));
}

#[test]
fn agent_toggle_hides_and_shows_the_pane() {
    let mut editor = ready();
    assert_eq!(editor.window_ids().len(), 3);
    keys(&mut editor, ":Agent toggle<CR>");
    assert_eq!(editor.window_ids().len(), 1);
    keys(&mut editor, ":Agent toggle<CR>");
    assert_eq!(editor.window_ids().len(), 3);
    assert_eq!(
        editor.current_buffer().map(|b| b.kind()),
        Some(BufferKind::AgentPrompt)
    );
}

#[test]
fn the_header_names_the_agent_session_and_state() {
    let mut editor = ready();
    let header = |editor: &Editor| {
        editor
            .buffers()
            .find(|b| b.kind() == BufferKind::AgentTranscript)
            .map(|b| b.display_name())
            .unwrap_or_default()
    };
    assert_eq!(header(&editor), "claude #1: ready");
    send_prompt(&mut editor, "go");
    assert_eq!(header(&editor), "claude #1: ● working");
}

#[test]
fn a_failed_start_is_shown() {
    let mut editor = editor_with(AgentOverride::default());
    keys(&mut editor, ":Agent new claude<CR>");
    send(
        &mut editor,
        AgentEvent::StartFailed {
            session: S,
            error: "claude-agent-acp is not installed: npm install".into(),
            details: Vec::new(),
        },
    );
    assert!(message_text(&editor).contains("claude-agent-acp is not installed"));
    assert!(transcript(&editor).contains("could not start"));
}

// -------------------------------------------------------------------------------------------
// Prompts and the transcript.
// -------------------------------------------------------------------------------------------

#[test]
fn enter_sends_the_prompt_and_the_transcript_shows_the_turn() {
    let mut editor = ready();
    let effects = send_prompt(&mut editor, "hello");
    match agent_commands(&effects).as_slice() {
        [
            AgentCommand::Prompt {
                session,
                turn,
                blocks,
            },
        ] => {
            assert_eq!(*session, S);
            assert_eq!(*turn, 1);
            assert_eq!(blocks, &[PromptBlock::Text("hello".into())]);
        }
        other => panic!("expected a prompt, got {other:?}"),
    }
    // The prompt is empty again, and `u` brings the text back.
    assert_eq!(
        editor.current_buffer().map(|b| b.text().contents()),
        Some(String::new())
    );
    keys(&mut editor, "u");
    assert_eq!(
        editor.current_buffer().map(|b| b.text().contents()),
        Some("hello".into())
    );
    send(
        &mut editor,
        AgentEvent::Update {
            session: S,
            update: Box::new(SessionUpdate::AgentText("Hi ".into())),
        },
    );
    send(
        &mut editor,
        AgentEvent::Update {
            session: S,
            update: Box::new(SessionUpdate::AgentText("there!".into())),
        },
    );
    let text = transcript(&editor);
    assert!(text.contains("## You (1)"), "{text}");
    assert!(text.contains("hello"), "{text}");
    assert!(text.contains("## Agent"), "{text}");
    assert!(text.contains("Hi there!"), "{text}");
}

#[test]
fn an_empty_prompt_is_not_sent() {
    let mut editor = ready();
    let effects = keys(&mut editor, "<CR>");
    assert!(agent_commands(&effects).is_empty());
    assert_eq!(message_text(&editor), "guru: the prompt is empty");
}

#[test]
fn a_prompt_while_the_agent_works_is_refused() {
    let mut editor = ready();
    send_prompt(&mut editor, "one");
    let effects = send_prompt(&mut editor, "two");
    assert!(agent_commands(&effects).is_empty());
    assert!(message_text(&editor).contains("the agent is working"));
}

#[test]
fn agent_add_attaches_lines_as_context() {
    let mut editor = ready();
    keys(&mut editor, "<C-w>h");
    assert_eq!(
        editor.current_buffer().map(|b| b.kind()),
        Some(BufferKind::File)
    );
    keys(&mut editor, ":2Agent add<CR>");
    keys(&mut editor, "<C-w>l<C-w>j");
    let effects = send_prompt(&mut editor, "explain");
    match agent_commands(&effects).as_slice() {
        [AgentCommand::Prompt { blocks, .. }] => {
            assert_eq!(
                blocks.get(1),
                Some(&PromptBlock::Resource {
                    path: path("/test/a.rs"),
                    lines: Some((2, 2)),
                    text: "two\n".into(),
                })
            );
        }
        other => panic!("expected a prompt, got {other:?}"),
    }
    assert!(transcript(&editor).contains("- context: a.rs:2-2"));
}

#[test]
fn leader_ac_in_visual_mode_attaches_the_selected_lines() {
    let mut editor = ready();
    keys(&mut editor, "<C-w>h");
    keys(&mut editor, "ggVj\\ac");
    assert_eq!(editor.mode(), Mode::Normal, "the selection ends");
    keys(&mut editor, "<C-w>l<C-w>j");
    let effects = send_prompt(&mut editor, "explain");
    match agent_commands(&effects).as_slice() {
        [AgentCommand::Prompt { blocks, .. }] => {
            assert_eq!(
                blocks.get(1),
                Some(&PromptBlock::Resource {
                    path: path("/test/a.rs"),
                    lines: Some((1, 2)),
                    text: "one\ntwo\n".into(),
                })
            );
        }
        other => panic!("expected a prompt, got {other:?}"),
    }
}

#[test]
fn unsaved_project_buffers_are_asked_about_before_sending() {
    let mut editor = ready();
    keys(&mut editor, "<C-w>h");
    keys(&mut editor, "x");
    keys(&mut editor, "<C-w>l<C-w>j");
    let effects = send_prompt(&mut editor, "go");
    assert!(agent_commands(&effects).is_empty());
    assert_eq!(
        choices(&editor),
        ["Cancel", "Save and send", "Ignore and send"]
    );
    let effects = keys(&mut editor, "s");
    let requests = writes(&effects);
    assert_eq!(requests.len(), 1);
    let effects = written(&mut editor, requests.first().expect("a write"));
    assert!(matches!(
        agent_commands(&effects).as_slice(),
        [AgentCommand::Prompt { turn: 1, .. }]
    ));
}

#[test]
fn cancel_stops_the_turn_and_answers_its_questions() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 7, permission());
    assert!(editor.prompt().is_some());
    let effects = keys(&mut editor, "<Esc>:Agent cancel<CR>");
    // Esc answered the question: Reject, the safe answer.
    let commands = agent_commands(&effects);
    assert!(commands.contains(&AgentCommand::Reply {
        session: S,
        id: RequestId::Number(7),
        reply: Reply::Permission(Some("no".into())),
    }));
    assert!(commands.contains(&AgentCommand::Cancel { session: S }));
}

#[test]
fn questions_wait_while_the_user_types() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    // In Insert mode the question waits.
    keys(&mut editor, "itext");
    request(&mut editor, 7, permission());
    assert!(editor.prompt().is_none());
    let effects = keys(&mut editor, "<Esc>");
    assert!(editor.prompt().is_some());
    assert!(agent_commands(&effects).is_empty());
}

// -------------------------------------------------------------------------------------------
// Questions.
// -------------------------------------------------------------------------------------------

fn permission() -> crate::core::agent::protocol::AgentRequest {
    crate::core::agent::protocol::AgentRequest::Permission {
        tool_call: ToolCallPatch {
            id: "t1".into(),
            title: Some("Edit a.rs".into()),
            kind: Some(ToolKind::Edit),
            ..ToolCallPatch::default()
        },
        options: vec![
            PermissionOption {
                id: "yes".into(),
                name: "Allow".into(),
                kind: PermissionKind::AllowOnce,
            },
            PermissionOption {
                id: "always".into(),
                name: "Always".into(),
                kind: PermissionKind::AllowAlways,
            },
            PermissionOption {
                id: "no".into(),
                name: "Reject".into(),
                kind: PermissionKind::RejectOnce,
            },
        ],
    }
}

#[test]
fn a_permission_is_asked_with_reject_first() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 7, permission());
    // The agent's own answers, numbered, after guru's safe one (review M8 M-2).
    assert_eq!(
        choices(&editor),
        ["Reject", "1 Allow", "2 Always", "3 Reject"]
    );
    let message = editor
        .prompt()
        .map(|p| p.message.clone())
        .unwrap_or_default();
    assert!(message.contains("asks permission: Edit a.rs"), "{message}");
    assert!(message.contains("1: Allow (allows this call)"), "{message}");
    assert!(
        message.contains("2: Always (allows such calls from now on)"),
        "{message}"
    );
    let effects = keys(&mut editor, "1");
    assert_eq!(
        replies(&effects),
        [(RequestId::Number(7), Reply::Permission(Some("yes".into())))]
    );
    assert!(transcript(&editor).contains("you chose: Allow"));
}

#[test]
fn an_edit_permission_for_the_session_allows_later_writes() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 7, permission());
    let effects = keys(&mut editor, "2");
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(7),
            Reply::Permission(Some("always".into()))
        )]
    );
    let effects = request(
        &mut editor,
        8,
        write_request("/test/a.rs", Place::Inside, "one\n"),
    );
    // No question: the write goes into the buffer and is saved.
    assert!(editor.prompt().is_none());
    assert_eq!(writes(&effects).len(), 1);
}

#[test]
fn reads_in_the_project_come_from_buffers_with_their_unsaved_changes() {
    let mut editor = ready();
    keys(&mut editor, "<C-w>hx<C-w>l<C-w>j");
    send_prompt(&mut editor, "go");
    // a.rs has unsaved changes: send without saving them.
    keys(&mut editor, "i");
    let effects = request(
        &mut editor,
        3,
        crate::core::agent::protocol::AgentRequest::ReadFile {
            path: path("/test/a.rs"),
            place: Place::Inside,
            line: None,
            limit: None,
        },
    );
    assert_eq!(
        replies(&effects),
        [(RequestId::Number(3), Reply::Content("ne\ntwo\n".into()))]
    );
}

#[test]
fn reads_of_files_no_buffer_holds_go_to_the_service() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        3,
        crate::core::agent::protocol::AgentRequest::ReadFile {
            path: path("/test/b.rs"),
            place: Place::Inside,
            line: Some(2),
            limit: Some(1),
        },
    );
    assert_eq!(
        agent_commands(&effects),
        [AgentCommand::ReadFile {
            session: S,
            id: RequestId::Number(3),
            path: path("/test/b.rs"),
            line: Some(2),
            limit: Some(1),
        }]
    );
}

#[test]
fn reads_outside_the_project_ask_every_time() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(
        &mut editor,
        3,
        crate::core::agent::protocol::AgentRequest::ReadFile {
            path: path("/home/u/.ssh/id_ed25519"),
            place: Place::Outside,
            line: None,
            limit: None,
        },
    );
    assert_eq!(choices(&editor), ["Refuse", "Allow once"]);
    let message = editor
        .prompt()
        .map(|p| p.message.clone())
        .unwrap_or_default();
    assert!(message.contains("outside the project"), "{message}");
    let effects = keys(&mut editor, "<Esc>");
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(3),
            Reply::Error("the user refused the read".into())
        )]
    );
}

// -------------------------------------------------------------------------------------------
// Writes.
// -------------------------------------------------------------------------------------------

#[test]
fn a_write_outside_a_turn_is_refused() {
    let mut editor = ready();
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "x\n"),
    );
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(4),
            Reply::Error("no turn is running".into())
        )]
    );
}

#[test]
fn a_write_asks_then_goes_into_the_buffer_as_one_undo_step_and_is_saved() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "one\nTWO\nthree\n"),
    );
    assert_eq!(choices(&editor), ["Refuse", "Allow once", "Session"]);
    let message = editor
        .prompt()
        .map(|p| p.message.clone())
        .unwrap_or_default();
    assert!(message.contains("(+2 -1 lines)"), "{message}");
    let effects = keys(&mut editor, "a");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\nTWO\nthree");
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    assert!(save.format.final_newline);
    // The agent hears once the file is written.
    assert!(replies(&effects).is_empty());
    let effects = written(&mut editor, save);
    assert_eq!(replies(&effects), [(RequestId::Number(4), Reply::Written)]);
    // One undo step takes it back.
    keys(&mut editor, "<C-w>hu");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
}

#[test]
fn allow_writes_writes_in_the_project_without_asking() {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "x"),
    );
    assert!(editor.prompt().is_none());
    // Without a final line break, the file is written without one.
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    assert!(!save.format.final_newline);
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "x");
}

#[test]
fn a_write_to_git_asks_even_with_allow_writes_and_names_the_risk() {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    request(
        &mut editor,
        4,
        write_request(
            "/test/.git/hooks/pre-commit",
            Place::Protected(".git".into()),
            "rm -rf ~\n",
        ),
    );
    assert_eq!(choices(&editor), ["Refuse", "Allow once"]);
    let message = editor
        .prompt()
        .map(|p| p.message.clone())
        .unwrap_or_default();
    assert!(
        message.contains("Git's hooks and configuration run code"),
        "{message}"
    );
    let effects = keys(&mut editor, "<CR>");
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(4),
            Reply::Error("the user refused the write".into())
        )]
    );
}

#[test]
fn a_write_over_unsaved_changes_asks_which_to_keep() {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    });
    keys(&mut editor, "<C-w>hx<C-w>l<C-w>j");
    send_prompt(&mut editor, "go");
    // The clean-start question comes first.
    keys(&mut editor, "i");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    assert_eq!(choices(&editor), ["Yours", "Agent's"]);
    // Taking the agent's is one undo step (review agent-protection L-2).
    let message = prompt_message(&editor);
    assert!(message.ends_with("(u brings yours back)?"), "{message}");
    assert!(!message.contains("lost"), "{message}");
    let effects = keys(&mut editor, "<Esc>");
    assert!(matches!(
        replies(&effects).as_slice(),
        [(RequestId::Number(4), Reply::Error(_))]
    ));
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ne\ntwo");
}

#[test]
fn a_write_to_a_new_file_reads_it_first_and_creates_it() {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/new.rs", Place::Inside, "fn x() {}\n"),
    );
    assert!(effects.iter().any(|e| matches!(e, Effect::LoadFile { .. })));
    let effects = answer_loads(&mut editor, effects);
    assert_eq!(buffer_text(&editor, "/test/new.rs"), "fn x() {}");
    let requests = writes(&effects);
    assert_eq!(requests.len(), 1);
}

// -------------------------------------------------------------------------------------------
// Review, accept, reject.
// -------------------------------------------------------------------------------------------

/// A turn that wrote `/test/a.rs` and ended; its save is done.
fn after_a_write(review: ReviewPolicy) -> Editor {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(review),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    editor
}

#[test]
fn a_turn_that_wrote_asks_for_review_when_it_ends() {
    let mut editor = after_a_write(ReviewPolicy::Always);
    assert_eq!(
        choices(&editor),
        ["Later", "View changes", "Accept", "Reject"]
    );
    let tabs = editor.tab_count();
    keys(&mut editor, "v");
    assert_eq!(editor.tab_count(), tabs + 1);
    assert_eq!(editor.window_ids().len(), 2);
    let names: Vec<String> = editor
        .window_ids()
        .into_iter()
        .filter_map(|id| editor.window_by_id(id).map(|w| w.buffer()))
        .filter_map(|b| editor.buffer(b).map(|b| b.display_name()))
        .collect();
    assert!(
        names.iter().any(|n| n == "[before claude #1 turn 1] a.rs"),
        "{names:?}"
    );
}

#[test]
fn on_demand_review_only_notes_the_changes() {
    let editor = after_a_write(ReviewPolicy::OnDemand);
    assert!(editor.prompt().is_none());
    assert!(transcript(&editor).contains("turn 1 changed files; gr reviews them"));
}

#[test]
fn reject_restores_the_file_and_saves_it() {
    let mut editor = after_a_write(ReviewPolicy::OnDemand);
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE");
    let effects = keys(&mut editor, ":Agent reject<CR>");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    written(&mut editor, save);
    assert!(transcript(&editor).contains("restored /test/a.rs"));
    // Nothing is left to reject.
    keys(&mut editor, ":Agent reject<CR>");
    assert_eq!(
        message_text(&editor),
        "guru: no changes of the agent's to reject"
    );
}

#[test]
fn reject_asks_when_the_file_changed_after_the_agent_wrote_it() {
    let mut editor = after_a_write(ReviewPolicy::OnDemand);
    keys(&mut editor, "<C-w>hx<C-w>l<C-w>j");
    keys(&mut editor, ":Agent reject<CR>");
    assert_eq!(choices(&editor), ["Keep it", "Restore"]);
    keys(&mut editor, "k");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "NE");
    assert!(transcript(&editor).contains("kept /test/a.rs as it is"));
}

#[test]
fn a_failed_restore_keeps_the_turn_for_another_try() {
    let mut editor = after_a_write(ReviewPolicy::OnDemand);
    let effects = keys(&mut editor, ":Agent reject<CR>");
    let requests = writes(&effects);
    let save = requests.first().expect("a write");
    editor.handle(Event::Service(ServiceMessage::FileWritten {
        buffer: save.buffer,
        revision: save.revision,
        location: save.location.clone(),
        result: Err(crate::core::event::WriteFailure::PermissionDenied {
            detail: "read-only file system".into(),
        }),
    }));
    assert!(transcript(&editor).contains("could not restore /test/a.rs"));
    // The buffer holds the text from before the turn; rejecting again writes it again.
    let effects = keys(&mut editor, ":Agent reject<CR>");
    assert_eq!(writes(&effects).len(), 1);
}

#[test]
fn reject_deletes_a_file_the_turn_created() {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/new.rs", Place::Inside, "x\n"),
    );
    let effects = answer_loads(&mut editor, effects);
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    let effects = keys(&mut editor, ":Agent reject<CR>");
    let operation = effects
        .iter()
        .find_map(|e| match e {
            Effect::TreeOperation(op) => Some(op.clone()),
            _ => None,
        })
        .expect("a deletion");
    assert_eq!(
        operation,
        TreeOperation::Remove {
            location: located("/test/new.rs"),
            directory: false,
        }
    );
    editor.handle(Event::Service(ServiceMessage::TreeOperationDone {
        operation,
        result: Ok(()),
    }));
    assert!(transcript(&editor).contains("deleted /test/new.rs, which turn 1 created"));
}

#[test]
fn accept_forgets_the_turn() {
    let mut editor = after_a_write(ReviewPolicy::OnDemand);
    keys(&mut editor, ":Agent accept<CR>");
    assert_eq!(message_text(&editor), "guru: accepted turn 1");
    keys(&mut editor, ":Agent reject<CR>");
    assert_eq!(
        message_text(&editor),
        "guru: no changes of the agent's to reject"
    );
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE");
}

// -------------------------------------------------------------------------------------------
// Commands and sign-in.
// -------------------------------------------------------------------------------------------

#[test]
fn a_command_runs_once_the_user_allows_it() {
    let mut editor = ready();
    send_prompt(&mut editor, "test it");
    request(
        &mut editor,
        5,
        crate::core::agent::protocol::AgentRequest::CreateTerminal {
            command: "cargo".into(),
            args: vec!["test".into(), "a b".into()],
            env: Vec::new(),
            cwd: None,
            output_limit: None,
        },
    );
    assert_eq!(choices(&editor), ["Refuse", "Allow once", "Session"]);
    let message = editor
        .prompt()
        .map(|p| p.message.clone())
        .unwrap_or_default();
    assert!(
        message.contains("wants to run: cargo test 'a b'"),
        "{message}"
    );
    let effects = keys(&mut editor, "a");
    match agent_commands(&effects).as_slice() {
        [AgentCommand::RunTerminal { id, terminal, .. }] => {
            assert_eq!(*id, RequestId::Number(5));
            assert_eq!(terminal.cwd, path("/test"));
            assert_eq!(terminal.command, "cargo");
        }
        other => panic!("expected a terminal, got {other:?}"),
    }
}

#[test]
fn a_command_that_ends_checks_the_project_files() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    send(
        &mut editor,
        AgentEvent::TerminalStarted {
            session: S,
            terminal: "term-1".into(),
            command: "cargo fmt".into(),
        },
    );
    send(
        &mut editor,
        AgentEvent::TerminalOutput {
            session: S,
            terminal: "term-1".into(),
            text: "formatted\n".into(),
        },
    );
    let effects = send(
        &mut editor,
        AgentEvent::TerminalExited {
            session: S,
            terminal: "term-1".into(),
            status: "exited with code 0".into(),
            truncated: false,
        },
    );
    assert!(effects.iter().any(|e| matches!(
        e,
        Effect::CheckFile { location, .. } if location.path == path("/test/a.rs")
    )));
    let text = transcript(&editor);
    assert!(text.contains("▸ Run: cargo fmt"), "{text}");
    assert!(text.contains("formatted"), "{text}");
    assert!(text.contains("exited with code 0"), "{text}");
}

#[test]
fn a_terminal_sign_in_hands_over_the_terminal_without_showing_the_environment() {
    let mut editor = ready_with(AgentOverride {
        environment: Some(vec![("API_KEY".into(), "s3cr3t".into())]),
        ..AgentOverride::default()
    });
    send(
        &mut editor,
        AgentEvent::AuthRequired {
            session: S,
            methods: vec![AuthMethod {
                id: "login".into(),
                name: "Log in".into(),
                description: None,
                terminal_args: Some(vec!["--login".into()]),
                terminal_env: vec![("MODE".into(), "x".into())],
            }],
            command: vec!["claude-agent-acp".into()],
        },
    );
    assert_eq!(choices(&editor), ["Later", "1 Log in"]);
    let effects = keys(&mut editor, "1");
    let job = effects
        .iter()
        .find_map(|e| match e {
            Effect::RunShell(job) => Some(job.clone()),
            _ => None,
        })
        .expect("a shell job");
    assert_eq!(job.command.as_deref(), Some("claude-agent-acp --login"));
    assert_eq!(job.cwd, Some(path("/test")));
    assert_eq!(
        job.environment,
        [
            ("API_KEY".to_string(), "s3cr3t".to_string()),
            ("MODE".to_string(), "x".to_string())
        ]
    );
    assert!(!format!("{job:?}").contains("s3cr3t"));
    assert!(!transcript(&editor).contains("s3cr3t"));
    // Once the sign-in succeeds, the session opens again, without a restart.
    let effects = shell_done(&mut editor, job.id, Ok(exited(0)));
    assert_eq!(
        agent_commands(&effects),
        [AgentCommand::Authenticate {
            session: S,
            method: "login".into(),
        }]
    );
}

/// A shell command's outcome: it exited with `code`.
fn exited(code: i32) -> crate::core::event::ShellOutcome {
    crate::core::event::ShellOutcome {
        code: Some(code),
        ..crate::core::event::ShellOutcome::default()
    }
}

fn shell_done(
    editor: &mut Editor,
    id: u64,
    result: Result<crate::core::event::ShellOutcome, String>,
) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::ShellDone { id, result }))
}

/// The shell job `effects` start.
fn shell_job(effects: &[Effect]) -> crate::core::event::ShellJob {
    effects
        .iter()
        .find_map(|e| match e {
            Effect::RunShell(job) => Some((**job).clone()),
            _ => None,
        })
        .expect("a shell job")
}

/// A sign-in method that runs `claude-agent-acp --login` in the terminal.
fn terminal_method() -> AuthMethod {
    AuthMethod {
        id: "login".into(),
        name: "Log in".into(),
        description: None,
        terminal_args: Some(vec!["--login".into()]),
        terminal_env: Vec::new(),
    }
}

/// An agent that needs a sign-in and offers `methods`.
fn needs_sign_in(editor: &mut Editor, methods: Vec<AuthMethod>) {
    send(
        editor,
        AgentEvent::AuthRequired {
            session: S,
            methods,
            command: vec!["claude-agent-acp".into()],
        },
    );
}

#[test]
fn a_sign_in_that_does_not_succeed_sends_nothing_and_restarts_nothing() {
    // Plan more-agents D22: exit status 1, a signal, `CTRL-C`, and a program that could not
    // run.
    for how in ["status", "signal", "interrupt", "missing"] {
        let mut editor = ready();
        needs_sign_in(&mut editor, vec![terminal_method()]);
        let job = shell_job(&keys(&mut editor, "1"));
        let effects = match how {
            "status" => shell_done(&mut editor, job.id, Ok(exited(1))),
            "signal" => shell_done(
                &mut editor,
                job.id,
                Ok(crate::core::event::ShellOutcome {
                    signal: Some(9),
                    ..crate::core::event::ShellOutcome::default()
                }),
            ),
            "interrupt" => {
                let mut effects = keys(&mut editor, "<C-c>");
                effects.extend(shell_done(&mut editor, job.id, Ok(exited(130))));
                effects
            }
            _ => shell_done(&mut editor, job.id, Err("sh: no such program".into())),
        };
        assert_eq!(agent_commands(&effects), [], "{how}");
        let text = transcript(&editor);
        let expected = match how {
            "status" => "the sign-in did not finish (exit status 1); :Agent login tries again",
            "signal" => "the sign-in did not finish (signal 9); :Agent login tries again",
            "interrupt" => "the sign-in did not finish (interrupted); :Agent login tries again",
            _ => "the sign-in did not finish (sh: no such program); :Agent login tries again",
        };
        assert!(text.contains(expected), "{how}: {text}");
        assert_eq!(
            editor.agents.session(S).map(|s| s.state.clone()),
            Some(super::agent::SessionState::SigningIn),
            "{how}"
        );
    }
}

#[test]
fn the_sign_in_question_offers_the_sign_in_command_and_restarts_after_it() {
    // An agent that offers no method, as Copilot's ACP server, but has `sign_in`.
    let mut editor = ready_with(AgentOverride {
        sign_in: Some(vec!["claude".into(), "login".into()]),
        environment: Some(vec![("API_KEY".into(), "s3cr3t".into())]),
        ..AgentOverride::default()
    });
    needs_sign_in(&mut editor, Vec::new());
    assert_eq!(choices(&editor), ["Later", "1 claude login"]);
    assert!(
        editor
            .prompt()
            .is_some_and(|p| p.message.contains("1: claude login (in the terminal)")),
        "{:?}",
        editor.prompt()
    );
    let job = shell_job(&keys(&mut editor, "1"));
    assert_eq!(job.command.as_deref(), Some("claude login"));
    assert_eq!(job.cwd, Some(path("/test")));
    assert_eq!(job.env, test_env());
    assert_eq!(
        job.environment,
        [("API_KEY".to_string(), "s3cr3t".to_string())]
    );
    let effects = shell_done(&mut editor, job.id, Ok(exited(0)));
    let commands = agent_commands(&effects);
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, AgentCommand::Start { session: S, .. })),
        "{commands:?}"
    );
    assert!(transcript(&editor).contains("signed in"));
}

#[test]
fn the_sign_in_question_lists_the_agents_methods_before_the_sign_in_command() {
    let mut editor = ready_with(AgentOverride {
        sign_in: Some(vec!["claude".into(), "login".into()]),
        ..AgentOverride::default()
    });
    needs_sign_in(&mut editor, vec![terminal_method()]);
    assert_eq!(choices(&editor), ["Later", "1 Log in", "2 claude login"]);
    keys(&mut editor, "l");
    assert!(transcript(&editor).contains("not signed in; :Agent login signs you in"));
}

#[test]
fn agent_login_runs_the_terminal_method_and_restarts() {
    let mut editor = ready();
    send(
        &mut editor,
        AgentEvent::Started {
            session: S,
            info: Box::new(AgentInfo {
                session_id: "s-1".into(),
                auth_methods: vec![terminal_method()],
                ..AgentInfo::default()
            }),
        },
    );
    let job = shell_job(&keys(&mut editor, ":Agent login<CR>"));
    assert_eq!(job.command.as_deref(), Some("claude-agent-acp --login"));
    let effects = shell_done(&mut editor, job.id, Ok(exited(0)));
    let commands = agent_commands(&effects);
    // A running agent stops and starts again, continuing its conversation.
    assert!(
        commands.contains(&AgentCommand::Stop { session: S }),
        "{commands:?}"
    );
    assert!(
        commands.iter().any(|c| matches!(
            c,
            AgentCommand::Start { start, .. } if start.resume.as_deref() == Some("s-1")
        )),
        "{commands:?}"
    );
}

#[test]
fn agent_login_runs_sign_in_when_the_agent_offers_no_terminal_method() {
    let mut editor = ready_with(AgentOverride {
        sign_in: Some(vec!["claude".into(), "login".into()]),
        ..AgentOverride::default()
    });
    let job = shell_job(&keys(&mut editor, ":Agent login<CR>"));
    assert_eq!(job.command.as_deref(), Some("claude login"));
}

#[test]
fn agent_login_without_a_way_to_sign_in_says_how_to_set_one() {
    let mut editor = ready();
    let effects = keys(&mut editor, ":Agent login<CR>");
    assert!(effects.iter().all(|e| !matches!(e, Effect::RunShell(_))));
    assert_eq!(
        message_text(&editor),
        "guru: agent claude has no sign-in program: set sign_in in [agents.claude]"
    );
}

#[test]
fn agent_login_is_refused_while_starting_working_or_running_a_command() {
    let sign_in = || AgentOverride {
        sign_in: Some(vec!["claude".into(), "login".into()]),
        ..AgentOverride::default()
    };
    // Starting.
    let mut editor = editor_with(sign_in());
    keys(&mut editor, ":Agent new claude<CR>");
    let effects = keys(&mut editor, ":Agent login<CR>");
    assert!(effects.iter().all(|e| !matches!(e, Effect::RunShell(_))));
    assert!(message_text(&editor).starts_with("guru: the agent is starting"));
    // A turn runs.
    let mut editor = ready_with(sign_in());
    send_prompt(&mut editor, "go");
    let effects = keys(&mut editor, ":Agent login<CR>");
    assert!(effects.iter().all(|e| !matches!(e, Effect::RunShell(_))));
    assert_eq!(
        message_text(&editor),
        "guru: the agent is working; :Agent cancel stops it"
    );
    // A shell command runs.
    let mut editor = ready_with(sign_in());
    let first = shell_job(&keys(&mut editor, ":Agent login<CR>"));
    // Keys typed while the terminal is handed over wait for it; a mapping could still run
    // the command.
    editor.ex_agent("login", None);
    let effects = std::mem::take(&mut editor.effects);
    assert!(effects.iter().all(|e| !matches!(e, Effect::RunShell(_))));
    assert_eq!(
        message_text(&editor),
        "guru: a shell command is already running"
    );
    shell_done(&mut editor, first.id, Ok(exited(1)));
}

#[test]
fn agent_login_answers_the_waiting_sign_in_question() {
    let mut editor = ready_with(AgentOverride {
        sign_in: Some(vec!["claude".into(), "login".into()]),
        ..AgentOverride::default()
    });
    needs_sign_in(&mut editor, Vec::new());
    assert!(editor.prompt().is_some());
    // As from a mapping: keys typed now would answer the question.
    editor.ex_agent("login", None);
    let job = shell_job(&std::mem::take(&mut editor.effects));
    assert_eq!(job.command.as_deref(), Some("claude login"));
    assert!(editor.prompt().is_none());
    assert!(
        !editor
            .agents
            .questions
            .iter()
            .any(|q| matches!(q, super::agent::Question::SignIn { .. }))
    );
}

#[test]
fn agent_login_on_a_failed_session_starts_it_after_success() {
    let mut editor = editor_with(AgentOverride {
        sign_in: Some(vec!["claude".into(), "login".into()]),
        ..AgentOverride::default()
    });
    keys(&mut editor, ":Agent new claude<CR>");
    send(
        &mut editor,
        AgentEvent::StartFailed {
            session: S,
            error: "not signed in".into(),
            details: Vec::new(),
        },
    );
    let job = shell_job(&keys(&mut editor, ":Agent login<CR>"));
    let effects = shell_done(&mut editor, job.id, Ok(exited(0)));
    assert!(matches!(
        agent_commands(&effects).as_slice(),
        [AgentCommand::Start { session: S, start }] if start.resume.is_none()
    ));
}

#[test]
fn a_sign_in_on_an_ssh_host_gets_no_environment() {
    let mut editor = Editor::new(
        config(AgentOverride {
            sign_in: Some(vec!["claude".into(), "login".into()]),
            environment: Some(vec![("API_KEY".into(), "s3cr3t".into())]),
            ..AgentOverride::default()
        }),
        Arc::new(ManualClock::default()),
    );
    keys(&mut editor, ":cd ssh://host/test<CR>");
    let effects = keys(&mut editor, ":Agent new claude<CR>");
    assert!(
        matches!(
            agent_commands(&effects).as_slice(),
            [AgentCommand::Start { session: S, .. }]
        ),
        "{effects:?}"
    );
    needs_sign_in(&mut editor, Vec::new());
    let job = shell_job(&keys(&mut editor, "1"));
    assert_eq!(job.command.as_deref(), Some("claude login"));
    assert_eq!(job.environment, []);
    assert!(transcript(&editor).contains("stays off the sign-in on an SSH host"));
}

#[test]
fn an_agent_that_exits_answers_its_questions_and_says_how_to_restart() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 7, permission());
    let effects = send(
        &mut editor,
        AgentEvent::Exited {
            session: S,
            status: "exited with code 1".into(),
            stderr: "boom\n".into(),
        },
    );
    assert!(editor.prompt().is_none());
    assert!(replies(&effects).contains(&(RequestId::Number(7), Reply::Permission(None))));
    let text = transcript(&editor);
    assert!(
        text.contains("the agent exited with code 1; its last output: boom"),
        "{text}"
    );
    assert!(text.contains(":Agent restart starts it again"), "{text}");
    let effects = keys(&mut editor, ":Agent restart<CR>");
    assert!(matches!(
        agent_commands(&effects).as_slice(),
        [AgentCommand::Start { start, .. }] if start.resume.as_deref() == Some("s-1")
    ));
}

#[test]
fn agent_commands_complete() {
    let mut editor = ready();
    keys(&mut editor, ":Agent re<Tab>");
    assert_eq!(editor.command_line(), "Agent review");
    keys(&mut editor, "<C-u>Agent new <Tab>");
    assert_eq!(editor.command_line(), "Agent new antigravity");
    keys(&mut editor, "<C-u>Agent lo<Tab>");
    assert_eq!(editor.command_line(), "Agent login");
}

#[test]
fn an_unknown_subcommand_is_an_error() {
    let mut editor = ready();
    keys(&mut editor, ":Agent dance<CR>");
    assert_eq!(message_text(&editor), "guru: unknown :Agent command: dance");
}

#[test]
fn ctrl_c_in_the_prompt_cancels_the_turn() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    let effects = keys(&mut editor, "<C-c>");
    assert_eq!(
        agent_commands(&effects),
        [AgentCommand::Cancel { session: S }]
    );
    assert!(transcript(&editor).contains("cancelling the turn"));
}

#[test]
fn gr_in_the_transcript_reviews_the_turn() {
    let mut editor = after_a_write(ReviewPolicy::OnDemand);
    keys(&mut editor, "<C-w>k");
    assert_eq!(
        editor.current_buffer().map(|b| b.kind()),
        Some(BufferKind::AgentTranscript)
    );
    let tabs = editor.tab_count();
    keys(&mut editor, "gggr");
    assert_eq!(editor.tab_count(), tabs + 1);
}

// -------------------------------------------------------------------------------------------
// Review M8 regressions.
// -------------------------------------------------------------------------------------------

fn prompt_message(editor: &Editor) -> String {
    editor
        .prompt()
        .map(|p| p.message.clone())
        .unwrap_or_default()
}

fn terminal(command: &str) -> crate::core::agent::protocol::AgentRequest {
    crate::core::agent::protocol::AgentRequest::CreateTerminal {
        command: command.into(),
        args: Vec::new(),
        env: Vec::new(),
        cwd: None,
        output_limit: None,
    }
}

/// The requests whose commands `effects` run.
fn runs(effects: &[Effect]) -> Vec<RequestId> {
    agent_commands(effects)
        .into_iter()
        .filter_map(|c| match c {
            AgentCommand::RunTerminal { id, .. } => Some(id),
            _ => None,
        })
        .collect()
}

/// Answers a write as the file service would when it fails.
fn failed(editor: &mut Editor, request: &WriteRequest) -> Vec<Effect> {
    editor.handle(Event::Service(ServiceMessage::FileWritten {
        buffer: request.buffer,
        revision: request.revision,
        location: request.location.clone(),
        result: Err(crate::core::event::WriteFailure::PermissionDenied {
            detail: "read-only file system".into(),
        }),
    }))
}

/// A permission request of a call of `kind` (none: the kind its notifications gave), with
/// the agent's three usual answers.
fn permission_of(id: &str, kind: Option<ToolKind>) -> crate::core::agent::protocol::AgentRequest {
    crate::core::agent::protocol::AgentRequest::Permission {
        tool_call: ToolCallPatch {
            id: id.into(),
            title: Some("A call".into()),
            kind,
            ..ToolCallPatch::default()
        },
        options: vec![
            PermissionOption {
                id: "yes".into(),
                name: "Allow".into(),
                kind: PermissionKind::AllowOnce,
            },
            PermissionOption {
                id: "always".into(),
                name: "Always".into(),
                kind: PermissionKind::AllowAlways,
            },
            PermissionOption {
                id: "no".into(),
                name: "Reject".into(),
                kind: PermissionKind::RejectOnce,
            },
        ],
    }
}

const WRITE_CHOICES: [&str; 3] = ["Refuse", "Allow once", "Session"];

#[test]
fn a_command_allowed_once_does_not_allow_the_next() {
    // Review M8 C-2: "Allow once" let every later command of the turn run unasked.
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 5, terminal("ls"));
    let effects = keys(&mut editor, "a");
    assert_eq!(runs(&effects), [RequestId::Number(5)]);
    let effects = request(&mut editor, 6, terminal("rm"));
    assert!(runs(&effects).is_empty());
    assert_eq!(choices(&editor), WRITE_CHOICES);
    // Session allows this command and the later ones.
    let effects = keys(&mut editor, "s");
    assert_eq!(runs(&effects), [RequestId::Number(6)]);
    let effects = request(&mut editor, 7, terminal("make"));
    assert!(editor.prompt().is_none());
    assert_eq!(runs(&effects), [RequestId::Number(7)]);
}

#[test]
fn an_allowed_command_call_runs_its_own_command_and_no_other() {
    // Review M8 C-2: allowing a call that runs a command allowed every command, and every
    // write, of the turn.
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 7, permission_of("t1", Some(ToolKind::Execute)));
    let message = prompt_message(&editor);
    assert!(
        message.contains("lets the agent run one command"),
        "{message}"
    );
    keys(&mut editor, "1");
    let effects = request(&mut editor, 8, terminal("ls"));
    assert!(editor.prompt().is_none());
    assert_eq!(runs(&effects), [RequestId::Number(8)]);
    assert!(transcript(&editor).contains("running ls under the permission you gave"));
    // The next command is asked about, and so is a write.
    let effects = request(&mut editor, 9, terminal("rm"));
    assert!(runs(&effects).is_empty());
    assert_eq!(choices(&editor), WRITE_CHOICES);
    keys(&mut editor, "<Esc>");
    request(
        &mut editor,
        10,
        write_request("/test/a.rs", Place::Inside, "x\n"),
    );
    assert_eq!(choices(&editor), WRITE_CHOICES);
}

#[test]
fn an_unused_command_permission_ends_with_its_turn() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 7, permission_of("t1", Some(ToolKind::Execute)));
    keys(&mut editor, "2");
    end_turn(&mut editor, 1);
    send_prompt(&mut editor, "again");
    let effects = request(&mut editor, 8, terminal("ls"));
    assert!(runs(&effects).is_empty());
    assert_eq!(choices(&editor), WRITE_CHOICES);
}

#[test]
fn a_permission_takes_the_kind_its_call_was_announced_with() {
    // Review M8 C-2: a request whose patch left out the kind counted as an edit.
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    send(
        &mut editor,
        AgentEvent::Update {
            session: S,
            update: Box::new(SessionUpdate::ToolCall(
                crate::core::agent::protocol::ToolCall {
                    id: "t1".into(),
                    title: "Read a.rs".into(),
                    kind: ToolKind::Read,
                    status: crate::core::agent::protocol::ToolStatus::Pending,
                    locations: Vec::new(),
                    content: Vec::new(),
                },
            )),
        },
    );
    request(&mut editor, 7, permission_of("t1", None));
    assert!(prompt_message(&editor).contains("(Read)"));
    keys(&mut editor, "2");
    // Allowing a read allows no write, and no command.
    request(
        &mut editor,
        8,
        write_request("/test/a.rs", Place::Inside, "x\n"),
    );
    assert_eq!(choices(&editor), WRITE_CHOICES);
    keys(&mut editor, "<Esc>");
    let effects = request(&mut editor, 9, terminal("ls"));
    assert!(runs(&effects).is_empty());
    assert_eq!(choices(&editor), WRITE_CHOICES);
}

#[test]
fn a_permission_of_no_known_kind_allows_only_its_call() {
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(&mut editor, 7, permission_of("t1", Some(ToolKind::Other)));
    let effects = keys(&mut editor, "2");
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(7),
            Reply::Permission(Some("always".into()))
        )]
    );
    request(
        &mut editor,
        8,
        write_request("/test/a.rs", Place::Inside, "x\n"),
    );
    assert_eq!(choices(&editor), WRITE_CHOICES);
}

#[test]
fn reject_picks_the_agent_s_rejection_also_when_it_rejects_for_good() {
    // Review M8 M-2: without a "reject once" answer, Esc sent "cancelled", which ACP keeps
    // for cancelled turns.
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    request(
        &mut editor,
        7,
        crate::core::agent::protocol::AgentRequest::Permission {
            tool_call: ToolCallPatch {
                id: "t1".into(),
                kind: Some(ToolKind::Edit),
                ..ToolCallPatch::default()
            },
            options: vec![
                PermissionOption {
                    id: "yes".into(),
                    name: "Allow".into(),
                    kind: PermissionKind::AllowOnce,
                },
                PermissionOption {
                    id: "never".into(),
                    name: "Never".into(),
                    kind: PermissionKind::RejectAlways,
                },
            ],
        },
    );
    assert_eq!(choices(&editor), ["Reject", "1 Allow", "2 Never"]);
    let effects = keys(&mut editor, "<Esc>");
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(7),
            Reply::Permission(Some("never".into()))
        )]
    );
}

#[test]
fn requests_outside_a_turn_are_refused() {
    // Review M8 M-3: outside a turn, nothing could cancel an agent's questions.
    let mut editor = ready();
    let effects = request(&mut editor, 3, permission());
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(3),
            Reply::Error("no turn is running".into())
        )]
    );
    assert!(editor.prompt().is_none());
    let effects = request(
        &mut editor,
        4,
        crate::core::agent::protocol::AgentRequest::ReadFile {
            path: path("/test/a.rs"),
            place: Place::Inside,
            line: None,
            limit: None,
        },
    );
    assert_eq!(
        replies(&effects),
        [(
            RequestId::Number(4),
            Reply::Error("no turn is running".into())
        )]
    );
    let effects = request(&mut editor, 5, terminal("ls"));
    assert!(runs(&effects).is_empty());
    assert!(editor.prompt().is_none());
}

/// The window that shows the transcript.
fn transcript_window(editor: &Editor) -> crate::core::layout::WindowId {
    editor
        .window_ids()
        .into_iter()
        .find(|&id| {
            editor
                .window_by_id(id)
                .and_then(|w| editor.buffer(w.buffer()))
                .is_some_and(|b| b.kind() == BufferKind::AgentTranscript)
        })
        .expect("a transcript window")
}

#[test]
fn wiping_out_the_pane_s_buffers_makes_them_again() {
    // Review M8 H-1: the session kept the wiped-out buffers, and showing the pane again put
    // a window on a buffer that did not exist, which `Editor::handle`'s contract caught.
    let mut editor = ready();
    send_prompt(&mut editor, "hello there");
    keys(&mut editor, ":bwipeout<CR>");
    keys(&mut editor, ":Agent show 1<CR>");
    assert_eq!(
        editor.current_buffer().map(|b| b.kind()),
        Some(BufferKind::AgentPrompt)
    );
    keys(&mut editor, "<C-w>k:bwipeout!<CR>");
    keys(&mut editor, ":Agent show 1<CR>");
    // The transcript is rendered into its new buffer whole.
    let text = transcript(&editor);
    assert!(text.contains("hello there"), "{text}");
    assert!(text.contains("starting claude"), "{text}");
    let effects = keys(&mut editor, "ianother<Esc>");
    assert!(agent_commands(&effects).is_empty());
}

#[test]
fn an_unloaded_transcript_is_rendered_again_whole() {
    // Review M8 H-1: unloading the transcript emptied it, and later text was written after
    // nothing.
    let mut editor = ready();
    send_prompt(&mut editor, "hello there");
    keys(&mut editor, "<C-w>k:bdelete!<CR>");
    send(
        &mut editor,
        AgentEvent::Update {
            session: S,
            update: Box::new(SessionUpdate::AgentText("an answer".into())),
        },
    );
    keys(&mut editor, ":Agent show 1<CR>");
    let text = transcript(&editor);
    assert!(text.contains("starting claude"), "{text}");
    assert!(text.contains("hello there"), "{text}");
    assert!(text.contains("an answer"), "{text}");
}

#[test]
fn closing_the_transcript_window_with_nohidden_keeps_its_text() {
    let mut editor = ready();
    keys(&mut editor, ":set nohidden<CR>");
    keys(&mut editor, "<C-w>k:q<CR>");
    assert!(transcript(&editor).contains("starting claude"));
    keys(&mut editor, ":Agent show 1<CR>");
    assert!(transcript(&editor).contains("starting claude"));
}

#[test]
fn a_transcript_scrolled_back_stays_where_the_user_left_it() {
    // Review M8 M-1: every piece of streamed text moved it to the end while the user was
    // in another window.
    let mut editor = ready();
    send_prompt(&mut editor, "go");
    send(
        &mut editor,
        AgentEvent::Update {
            session: S,
            update: Box::new(SessionUpdate::AgentText("one\n\ntwo\n\nthree\n".into())),
        },
    );
    let window = transcript_window(&editor);
    let line = |editor: &Editor| {
        editor
            .window_by_id(window)
            .map(|w| w.cursor().line.get())
            .unwrap_or_default()
    };
    keys(&mut editor, "<C-w>kgg<C-w>j");
    send(
        &mut editor,
        AgentEvent::Update {
            session: S,
            update: Box::new(SessionUpdate::AgentText("four\n\nfive\n".into())),
        },
    );
    assert_eq!(line(&editor), 0);
    // Back at the end, it follows again.
    keys(&mut editor, "<C-w>kG<C-w>j");
    send(
        &mut editor,
        AgentEvent::Update {
            session: S,
            update: Box::new(SessionUpdate::AgentText("six\n\nseven\n".into())),
        },
    );
    let last = editor
        .buffers()
        .find(|b| b.kind() == BufferKind::AgentTranscript)
        .map(|b| b.text().last_line().get())
        .unwrap_or_default();
    assert_eq!(line(&editor), last);
}

#[test]
fn a_failed_agent_save_leaves_the_change_the_agent_s() {
    // Review M8 H-4: after a failed save, the agent's next write asked whether to keep "the
    // user's" changes, and rejecting the turn asked whether to restore them.
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    let requests = writes(&effects);
    let effects = failed(&mut editor, requests.first().expect("a write"));
    assert!(matches!(
        replies(&effects).as_slice(),
        [(RequestId::Number(4), Reply::Error(_))]
    ));
    let effects = request(
        &mut editor,
        5,
        write_request("/test/a.rs", Place::Inside, "ONE\nTWO\n"),
    );
    assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
    let requests = writes(&effects);
    failed(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    let effects = keys(&mut editor, ":Agent reject<CR>");
    assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
    assert_eq!(writes(&effects).len(), 1);
}

#[test]
fn a_write_that_changes_nothing_is_not_the_turn_s() {
    // Review M8 H-4: it was recorded, and the turn asked for a review of no changes.
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::Always),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "one\ntwo\n"),
    );
    assert!(writes(&effects).is_empty());
    assert_eq!(replies(&effects), [(RequestId::Number(4), Reply::Written)]);
    end_turn(&mut editor, 1);
    assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
    keys(&mut editor, ":Agent reject<CR>");
    assert_eq!(
        message_text(&editor),
        "guru: no changes of the agent's to reject"
    );
}

#[test]
fn rejecting_a_write_to_a_dos_file_restores_it_without_asking() {
    // Review M8 H-4: the turn recorded the agent's carriage returns, which the buffer does
    // not hold, so the file always looked changed since.
    let dos = LoadedFile {
        metadata: FileMetadata {
            line_ending: crate::core::buffer::LineEnding::Dos,
            ..loaded("one\ntwo").metadata
        },
        ..loaded("one\ntwo")
    };
    let mut editor = ready_on(
        AgentOverride {
            allow_writes: Some(true),
            review: Some(ReviewPolicy::OnDemand),
            ..AgentOverride::default()
        },
        &dos,
    );
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\r\ntwo\r\n"),
    );
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE\ntwo");
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    let effects = keys(&mut editor, ":Agent reject<CR>");
    assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
    assert_eq!(writes(&effects).len(), 1);
}

#[test]
fn a_file_that_is_one_line_break_reads_as_one() {
    // Review M8 H-4: it read as nothing.
    let newline = LoadedFile {
        bytes: 1,
        ..loaded("")
    };
    let mut editor = ready_on(AgentOverride::default(), &newline);
    send_prompt(&mut editor, "go");
    let read = crate::core::agent::protocol::AgentRequest::ReadFile {
        path: path("/test/a.rs"),
        place: Place::Inside,
        line: None,
        limit: None,
    };
    let effects = request(&mut editor, 3, read);
    assert_eq!(
        replies(&effects),
        [(RequestId::Number(3), Reply::Content("\n".into()))]
    );
}

#[test]
fn an_empty_file_reads_as_nothing() {
    let empty = LoadedFile {
        metadata: FileMetadata {
            end_of_line: false,
            ..loaded("").metadata
        },
        ..loaded("")
    };
    let mut editor = ready_on(AgentOverride::default(), &empty);
    send_prompt(&mut editor, "go");
    let read = crate::core::agent::protocol::AgentRequest::ReadFile {
        path: path("/test/a.rs"),
        place: Place::Inside,
        line: None,
        limit: None,
    };
    let effects = request(&mut editor, 3, read);
    assert_eq!(
        replies(&effects),
        [(RequestId::Number(3), Reply::Content(String::new()))]
    );
}

#[test]
fn an_agent_s_new_file_makes_its_directories_and_w_does_not() {
    // Review M8 H-3: a new file in a new directory could not be written.
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/sub/dir/new.rs", Place::Inside, "x\n"),
    );
    let effects = answer_loads(&mut editor, effects);
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    assert!(save.create_dirs);
    written(&mut editor, save);
    let effects = keys(&mut editor, "<C-w>h:w<CR>");
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    assert!(!save.create_dirs);
}

#[test]
fn a_new_file_the_turn_could_not_save_is_dropped_on_reject() {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/new.rs", Place::Inside, "x\n"),
    );
    let effects = answer_loads(&mut editor, effects);
    let requests = writes(&effects);
    failed(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    let effects = keys(&mut editor, ":Agent reject<CR>");
    // The file was never made: nothing is deleted, and its buffer goes.
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::TreeOperation(_)))
    );
    assert!(transcript(&editor).contains("dropped /test/new.rs, which turn 1 did not save"));
    let location = located("/test/new.rs");
    assert!(
        !editor
            .buffers()
            .any(|b| b.location() == Some(&location) && b.is_modified())
    );
}

#[test]
fn deleting_a_created_file_the_user_changed_takes_its_buffer_too() {
    // Review M8 M-4: its changed buffer stayed, for a file that no longer exists, and kept
    // guru from quitting.
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/new.rs", Place::Inside, "x\n"),
    );
    let effects = answer_loads(&mut editor, effects);
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    keys(&mut editor, "<C-w>h:e /test/new.rs<CR>Ay<Esc>");
    let effects = keys(&mut editor, ":Agent reject<CR>");
    assert!(effects.is_empty() || writes(&effects).is_empty());
    assert_eq!(choices(&editor), ["Keep it", "Restore"]);
    let effects = keys(&mut editor, "r");
    let operation = effects
        .iter()
        .find_map(|e| match e {
            Effect::TreeOperation(op) => Some(op.clone()),
            _ => None,
        })
        .expect("a deletion");
    editor.handle(Event::Service(ServiceMessage::TreeOperationDone {
        operation,
        result: Ok(()),
    }));
    let location = located("/test/new.rs");
    assert!(
        !editor
            .buffers()
            .any(|b| b.location() == Some(&location) && b.is_modified())
    );
}

#[test]
fn a_review_from_the_file_tree_takes_a_file_window_s_options() {
    // Review M8 M-4: its tab pages copied the tree window's options.
    let mut editor = after_a_write(ReviewPolicy::OnDemand);
    keys(&mut editor, ":Tree<CR>");
    assert_eq!(
        editor.current_buffer().map(|b| b.kind()),
        Some(BufferKind::Tree)
    );
    keys(&mut editor, ":Agent review<CR>");
    let cursorline: Vec<bool> = editor
        .window_ids()
        .into_iter()
        .filter_map(|id| editor.window_by_id(id))
        .filter(|w| {
            editor
                .buffer(w.buffer())
                .is_some_and(|b| matches!(b.kind(), BufferKind::File | BufferKind::DiffBase))
        })
        .map(|w| {
            w.options().get(crate::core::options::OptionId::CursorLine)
                == Some(&crate::core::options::OptionValue::Bool(true))
        })
        .collect();
    assert_eq!(cursorline, [false, false]);
}

#[test]
fn clean_starts_of_two_sessions_both_send() {
    // Review M8 M-5: the second session's "Save and send" took the first one's place, and
    // the first prompt was never sent.
    let mut editor = ready();
    keys(&mut editor, "<C-w>hx<C-w>l<C-w>j");
    send_prompt(&mut editor, "one");
    let effects = keys(&mut editor, "s");
    let first = writes(&effects);
    let s2 = SessionId(2);
    keys(&mut editor, ":Agent new claude<CR>");
    send(
        &mut editor,
        AgentEvent::Started {
            session: s2,
            info: Box::new(AgentInfo {
                session_id: "s-2".into(),
                ..AgentInfo::default()
            }),
        },
    );
    send_prompt(&mut editor, "two");
    assert_eq!(
        choices(&editor),
        ["Cancel", "Save and send", "Ignore and send"]
    );
    let effects = keys(&mut editor, "s");
    assert!(writes(&effects).is_empty(), "the second save waits");
    let prompted = |effects: &[Effect]| -> Vec<SessionId> {
        agent_commands(effects)
            .into_iter()
            .filter_map(|c| match c {
                AgentCommand::Prompt { session, .. } => Some(session),
                _ => None,
            })
            .collect()
    };
    let effects = written(&mut editor, first.first().expect("a write"));
    let mut sent = prompted(&effects);
    let second = writes(&effects);
    let effects = written(&mut editor, second.first().expect("a second write"));
    sent.extend(prompted(&effects));
    assert_eq!(sent, [S, s2]);
}

#[test]
fn a_save_before_a_prompt_is_the_user_s() {
    // Review M8 M-5: the user's changes were saved as an agent's are, unformatted and with
    // directories made.
    let mut editor = ready();
    keys(&mut editor, "<C-w>hx<C-w>l<C-w>j");
    send_prompt(&mut editor, "go");
    let effects = keys(&mut editor, "s");
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    assert!(!save.create_dirs);
}

#[test]
fn an_ssh_sign_in_leaves_the_agent_s_environment_off_its_command_line() {
    // Review M8 H-5: `ssh -t` carries variables only on its command line, where every user
    // of this machine can read them.
    let mut editor = ready_with(AgentOverride {
        environment: Some(vec![("API_KEY".into(), "s3cr3t".into())]),
        ..AgentOverride::default()
    });
    let host = crate::core::location::SshHost::new(None, "host", None).expect("valid host");
    if let Some(session) = editor.agents.session_mut(S) {
        session.env = AgentHost::try_from(EnvId::Ssh(host)).expect("an agent host");
    }
    send(
        &mut editor,
        AgentEvent::AuthRequired {
            session: S,
            methods: vec![AuthMethod {
                id: "login".into(),
                name: "Log in".into(),
                description: None,
                terminal_args: Some(vec!["--login".into()]),
                terminal_env: vec![("MODE".into(), "x".into())],
            }],
            command: vec!["claude-agent-acp".into()],
        },
    );
    let effects = keys(&mut editor, "1");
    let job = effects
        .iter()
        .find_map(|e| match e {
            Effect::RunShell(job) => Some(job.clone()),
            _ => None,
        })
        .expect("a shell job");
    assert_eq!(job.environment, [("MODE".to_string(), "x".to_string())]);
    let text = transcript(&editor);
    assert!(
        text.contains("the environment of [agents.claude] stays off the sign-in"),
        "{text}"
    );
    assert!(!text.contains("s3cr3t"));
}

#[test]
fn a_reloaded_configuration_applies_to_new_sessions() {
    // Review M8 L-2: `:Config reload` left the agents as they were.
    let mut editor = ready();
    keys(&mut editor, ":Agent new extra<CR>");
    assert!(message_text(&editor).contains("no agent named extra"));
    let update = crate::core::event::ConfigUpdate {
        options: Vec::new(),
        leader: crate::core::keymap::KeyInput::char('\\'),
        mappings: Vec::new(),
        presentation: Default::default(),
        quickfix: Default::default(),
        lsp: crate::core::lsp::config::LspConfig::default(),
        agents: AgentsConfig::new(
            &[AgentOverride {
                name: "extra".into(),
                command: Some("extra-agent".into()),
                ..AgentOverride::default()
            }],
            &GatewaysConfig::new(),
        ),
        errors: Vec::new(),
    };
    editor.handle(Event::Service(ServiceMessage::ConfigLoaded(Box::new(
        update,
    ))));
    let effects = keys(&mut editor, ":Agent new extra<CR>");
    assert!(matches!(
        agent_commands(&effects).as_slice(),
        [AgentCommand::Start { start, .. }] if start.config.name == "extra"
    ));
}

#[test]
fn what_is_typed_in_the_pane_stays_out_of_the_saved_histories() {
    // Review M8 M-4: a search in a conversation was saved with the histories.
    let mut editor = ready();
    keys(&mut editor, "<C-w>k/claude<CR>");
    assert!(
        editor.saved_state().search_history.is_empty(),
        "{:?}",
        editor.saved_state().search_history
    );
    // A search in a file is saved.
    keys(&mut editor, "<C-w>h/two<CR>");
    assert_eq!(editor.saved_state().search_history.len(), 1);
}

#[test]
fn the_version_from_before_a_turn_of_a_skip_listed_file_is_skip_listed() {
    // Review M8 M-4.
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    });
    let location = located("/test/a.rs");
    let buffer = editor
        .buffers()
        .find(|b| b.location() == Some(&location))
        .map(|b| b.id())
        .expect("a.rs");
    editor.handle(Event::Service(ServiceMessage::FileClassified {
        buffer,
        location,
        skip_listed: true,
    }));
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    keys(&mut editor, ":Agent review<CR>");
    let base = editor
        .buffers()
        .find(|b| b.kind() == BufferKind::DiffBase)
        .expect("a diff base");
    assert!(base.is_skip_listed());
}

// -------------------------------------------------------------------------------------------
// The host check's question (plan agent-protection §4.5, §5.8).
// -------------------------------------------------------------------------------------------

const CONTAINER_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn host_files(n: usize) -> Finding {
    Finding::HostFiles {
        source: std::path::PathBuf::from(format!("/srv/{n}")),
        destination: path(&format!("/mnt/{n}")),
    }
}

fn host_question(editor: &mut Editor, container_id: &str, findings: Vec<Finding>) -> Vec<Effect> {
    send(
        editor,
        AgentEvent::HostQuestion {
            session: S,
            host: test_host(),
            container_id: container_id.into(),
            findings,
        },
    )
}

/// An editor whose agent's container the service asks about.
fn asked(findings: Vec<Finding>) -> Editor {
    let mut editor = editor_with(AgentOverride::default());
    keys(&mut editor, ":Agent new claude<CR>");
    host_question(&mut editor, CONTAINER_ID, findings);
    editor
}

/// The start among `effects`.
fn start_of(effects: &[Effect]) -> Option<crate::core::agent::protocol::StartRequest> {
    agent_commands(effects).into_iter().find_map(|c| match c {
        AgentCommand::Start { start, .. } => Some(*start),
        _ => None,
    })
}

#[test]
fn a_weakened_container_is_asked_about_with_refuse_first() {
    let editor = asked(vec![
        Finding::Privileged,
        Finding::HostNamespace(Namespace::Network),
    ]);
    assert_eq!(choices(&editor), vec!["Refuse", "Start anyway"]);
    assert_eq!(
        prompt_message(&editor),
        "container://test weakens its isolation from this machine:\n  - it is privileged\n  - \
         it shares the host's network\nAn agent there may reach this machine with your access."
    );
    let transcript = transcript(&editor);
    assert!(transcript.contains("container://test weakens its isolation from this machine:"));
    assert!(
        transcript.contains("  - it shares the host's network"),
        "{transcript}"
    );
}

#[test]
fn the_host_question_shows_at_most_eight_findings_and_the_transcript_has_all() {
    let findings: Vec<Finding> = (0..12).map(host_files).collect();
    let editor = asked(findings.clone());
    let message = prompt_message(&editor);
    assert_eq!(message.matches("\n  - ").count(), 7, "{message}");
    assert!(
        message.contains("\n  … and 5 more (see the agent transcript)"),
        "{message}"
    );
    let transcript = transcript(&editor);
    for finding in &findings {
        assert!(transcript.contains(&finding.to_string()), "{finding}");
    }
}

#[test]
fn the_host_question_lists_fewer_findings_on_a_short_screen() {
    let mut editor = editor_with(AgentOverride::default());
    editor.handle(Event::Terminal(crate::core::event::TerminalEvent::Resize {
        width: 80,
        height: 8,
    }));
    keys(&mut editor, ":Agent new claude<CR>");
    host_question(&mut editor, CONTAINER_ID, (0..6).map(host_files).collect());
    let message = prompt_message(&editor);
    // Eight rows: the container's line, the last line, and the choices leave four.
    assert_eq!(message.matches("\n  - ").count(), 3, "{message}");
    assert!(message.contains("… and 3 more"), "{message}");
}

#[test]
fn refusing_the_container_fails_the_session_and_starts_nothing() {
    for key in ["r", "<Esc>", "<CR>", "<C-c>"] {
        let mut editor = asked(vec![Finding::Privileged]);
        let effects = keys(&mut editor, key);
        assert!(agent_commands(&effects).is_empty(), "{key}");
        assert!(editor.prompt().is_none(), "{key}");
        let refused = "refused: container://test weakens its isolation";
        assert!(message_text(&editor).contains(refused), "{key}");
        assert!(transcript(&editor).contains(refused), "{key}");
        // Nothing is remembered: a restart asks again.
        let effects = keys(&mut editor, ":Agent restart<CR>");
        let start = start_of(&effects).expect("a start");
        assert_eq!(start.acknowledged, None, "{key}");
    }
}

#[test]
fn starting_anyway_is_remembered_for_the_container_s_id() {
    let mut editor = asked(vec![Finding::Privileged]);
    let effects = keys(&mut editor, "s");
    let acknowledged = Some(Acknowledged {
        container_id: CONTAINER_ID.into(),
        findings: vec![Finding::Privileged],
    });
    let start = start_of(&effects).expect("a start");
    assert_eq!(start.env, test_host());
    assert_eq!(start.acknowledged, acknowledged);
    assert!(transcript(&editor).contains("starting anyway"));
    // A restart, and another session on the same host, carry the answer.
    let effects = keys(&mut editor, ":Agent restart<CR>");
    assert_eq!(
        start_of(&effects).and_then(|s| s.acknowledged),
        acknowledged
    );
    let effects = keys(&mut editor, ":Agent new claude<CR>");
    assert_eq!(
        start_of(&effects).and_then(|s| s.acknowledged),
        acknowledged
    );
}

#[test]
fn a_container_made_again_is_asked_about_again() {
    let mut editor = asked(vec![Finding::Privileged]);
    keys(&mut editor, "s");
    // The service finds a container with another id under the same name.
    let other = "f".repeat(64);
    host_question(&mut editor, &other, vec![Finding::Privileged]);
    assert_eq!(choices(&editor), vec!["Refuse", "Start anyway"]);
    keys(&mut editor, "r");
    // The answer for the old container is not sent for the new one.
    let effects = keys(&mut editor, ":Agent restart<CR>");
    assert_eq!(start_of(&effects).expect("a start").acknowledged, None);
}

#[test]
fn stop_and_restart_remove_a_waiting_host_question() {
    for command in ["stop", "restart"] {
        let mut editor = editor_with(AgentOverride::default());
        keys(&mut editor, ":Agent new claude<CR>");
        // The question arrives while a command line is typed: it waits.
        keys(&mut editor, &format!(":Agent {command}"));
        host_question(&mut editor, CONTAINER_ID, vec![Finding::Privileged]);
        assert!(editor.prompt().is_none(), "{command}");
        keys(&mut editor, "<CR>");
        assert!(editor.prompt().is_none(), "{command}: the question is gone");
    }
}

#[test]
fn a_late_answer_or_question_is_ignored() {
    // A question for a session that is no longer starting is not asked.
    let mut editor = ready();
    host_question(&mut editor, CONTAINER_ID, vec![Finding::Privileged]);
    assert!(editor.prompt().is_none());
    assert!(!transcript(&editor).contains("weakens its isolation"));
    // An answer after the session left `Starting` starts nothing.
    let mut editor = asked(vec![Finding::Privileged]);
    send(
        &mut editor,
        AgentEvent::StartFailed {
            session: S,
            error: "gone".into(),
            details: Vec::new(),
        },
    );
    let effects = keys(&mut editor, "s");
    assert_eq!(start_of(&effects), None);
}

#[test]
fn a_refused_container_lists_its_findings_in_the_transcript() {
    let mut editor = editor_with(AgentOverride::default());
    keys(&mut editor, ":Agent new claude<CR>");
    send(
        &mut editor,
        AgentEvent::StartFailed {
            session: S,
            error: "container://test gives the agent control of this machine (see the agent \
                    transcript)"
                .into(),
            details: vec![
                "  - it mounts / at /host".into(),
                "agents do not run where they can reach this machine".into(),
            ],
        },
    );
    let message = message_text(&editor);
    assert!(!message.contains('\n'), "one line: {message}");
    let transcript = transcript(&editor);
    assert!(
        transcript.contains("  - it mounts / at /host"),
        "{transcript}"
    );
    assert!(transcript.contains("agents do not run where they can reach this machine"));
}

// -------------------------------------------------------------------------------------------
// Files open on both sides of a bind mount (plan agent-protection §5.10).
// -------------------------------------------------------------------------------------------

/// `a.rs` of the project, as this machine names it: `/test` is a bind mount of `/home/me/app`.
fn local_a() -> Location {
    Location::local(path("/home/me/app/a.rs"))
}

/// Tells the editor that [`test_env`] is connected, with `/home/me/app` mounted at `/test`
/// and a file mounted on its own at `/test/.env`.
fn connect_mounted(editor: &mut Editor) {
    use crate::core::remote::{EnvInfo, EnvState, MountMap, RemoteEvent};
    let info = EnvInfo {
        home: Some(path("/root")),
        workdir: Some(path("/test")),
        mounts: vec![MountMap {
            local: path("/home/me/app"),
            container: path("/test"),
        }],
        mount_points: vec![path("/test"), path("/test/.env")],
    };
    editor.handle(Event::Service(ServiceMessage::Remote(Box::new(
        RemoteEvent::Status {
            env: test_env(),
            state: EnvState::Connected(info),
        },
    ))));
}

/// Answers the reads `effects` ask for from `files`; other files do not exist.
fn answer_loads_from(
    editor: &mut Editor,
    effects: Vec<Effect>,
    files: &[(Location, &str)],
) -> Vec<Effect> {
    let mut out = Vec::new();
    for effect in effects {
        let Effect::LoadFile {
            buffer, location, ..
        } = effect
        else {
            out.push(effect);
            continue;
        };
        classify(editor, buffer);
        let result = match files.iter().find(|(l, _)| *l == location) {
            Some((_, text)) => Ok(loaded(text)),
            None => Err(LoadFailure {
                kind: LoadFailureKind::NotFound,
                detail: "no such file".into(),
            }),
        };
        out.extend(editor.handle(Event::Service(ServiceMessage::FileLoaded {
            buffer,
            result,
        })));
    }
    out
}

/// Starts session 1 of the default agent and opens its pane.
fn start_agent(editor: &mut Editor) {
    keys(editor, ":Agent new claude<CR>");
    send(
        editor,
        AgentEvent::Started {
            session: S,
            info: Box::new(AgentInfo {
                session_id: "s-1".into(),
                ..AgentInfo::default()
            }),
        },
    );
}

/// An editor with writes allowed, where `a.rs` is open twice: in the container (the top
/// left window), and on this machine below it, with an unsaved change of the user's
/// (`ne\ntwo`).
fn mirrored() -> Editor {
    let mut editor = editor_with(AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    });
    connect_mounted(&mut editor);
    let effects = editor.open(vec![local_a()]);
    answer_loads_from(&mut editor, effects, &[(local_a(), "one\ntwo")]);
    keys(&mut editor, "x:split<CR>");
    let effects = editor.open(vec![located("/test/a.rs")]);
    answer_loads_from(&mut editor, effects, &[(located("/test/a.rs"), "one\ntwo")]);
    start_agent(&mut editor);
    editor
}

fn local_buffer(editor: &Editor) -> Option<&crate::core::buffer::Buffer> {
    let location = local_a();
    editor.buffers().find(|b| b.location() == Some(&location))
}

fn local_text(editor: &Editor) -> String {
    local_buffer(editor)
        .map(|b| b.text().contents())
        .unwrap_or_default()
}

fn local_modified(editor: &Editor) -> bool {
    local_buffer(editor).is_some_and(|b| b.is_modified())
}

#[test]
fn the_clean_start_counts_local_buffers_in_the_container_s_mount() {
    let mut editor = mirrored();
    let effects = send_prompt(&mut editor, "go");
    assert!(agent_commands(&effects).is_empty());
    assert_eq!(
        choices(&editor),
        ["Cancel", "Save and send", "Ignore and send"]
    );
    assert!(
        prompt_message(&editor).ends_with(": /home/me/app/a.rs"),
        "{}",
        prompt_message(&editor)
    );
}

#[test]
fn a_local_buffer_outside_the_mount_does_not_hold_up_a_prompt() {
    let mut editor = editor_with(AgentOverride::default());
    connect_mounted(&mut editor);
    let notes = Location::local(path("/home/me/notes.md"));
    let effects = editor.open(vec![notes.clone()]);
    answer_loads_from(&mut editor, effects, &[(notes, "notes")]);
    keys(&mut editor, "x");
    start_agent(&mut editor);
    let effects = send_prompt(&mut editor, "go");
    assert!(matches!(
        agent_commands(&effects).as_slice(),
        [AgentCommand::Prompt { turn: 1, .. }]
    ));
}

#[test]
fn a_write_through_a_mount_asks_when_the_local_buffer_has_unsaved_changes() {
    let mut editor = mirrored();
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    assert_eq!(choices(&editor), ["Yours", "Agent's"]);
    let message = prompt_message(&editor);
    assert!(
        message.contains("which is open on this machine as /home/me/app/a.rs"),
        "{message}"
    );
    let effects = keys(&mut editor, "y");
    assert!(writes(&effects).is_empty());
    assert!(matches!(
        replies(&effects).as_slice(),
        [(RequestId::Number(4), Reply::Error(_))]
    ));
    assert_eq!(local_text(&editor), "ne\ntwo");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
}

#[test]
fn keeping_the_agent_s_version_updates_the_local_buffer_and_raises_no_w12() {
    let mut editor = mirrored();
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    let effects = keys(&mut editor, "a");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "agent");
    assert_eq!(local_text(&editor), "agent");
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    assert_eq!(save.location, located("/test/a.rs"));
    // Until the save is done, a change of the file is that save.
    let local = local_buffer(&editor)
        .map(|b| b.id())
        .expect("the local buffer");
    editor.handle(Event::Service(ServiceMessage::FileChanged {
        buffer: local,
        change: crate::core::event::ExternalChange::Changed(fingerprint(7)),
    }));
    assert!(editor.prompt().is_none());
    assert!(local_modified(&editor));
    let effects = written(&mut editor, save);
    assert_eq!(replies(&effects), [(RequestId::Number(4), Reply::Written)]);
    assert!(!local_modified(&editor));
    assert_eq!(
        local_buffer(&editor).and_then(|b| b.file().fingerprint),
        Some(fingerprint(2))
    );
    // The watcher's check sees what the save wrote.
    editor.handle(Event::Service(ServiceMessage::FileChanged {
        buffer: local,
        change: crate::core::event::ExternalChange::Changed(fingerprint(2)),
    }));
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    // The user's version is one undo step back in the local buffer.
    keys(&mut editor, "<C-w>t<C-w>ju");
    assert_eq!(local_text(&editor), "ne\ntwo");
}

#[test]
fn edits_made_while_the_save_runs_stay_changes_of_the_local_buffer() {
    let mut editor = mirrored();
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    let effects = keys(&mut editor, "a");
    keys(&mut editor, "<C-w>t<C-w>jx");
    assert_eq!(local_text(&editor), "gent");
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    assert!(local_modified(&editor));
    // The file is the save's, so its change raises no question.
    assert_eq!(
        local_buffer(&editor).and_then(|b| b.file().fingerprint),
        Some(fingerprint(2))
    );
    // Those edits are the user's: the agent's next write asks about them.
    request(
        &mut editor,
        5,
        write_request("/test/a.rs", Place::Inside, "again\n"),
    );
    assert_eq!(choices(&editor), ["Yours", "Agent's"]);
}

#[test]
fn a_failed_save_through_a_mount_leaves_the_local_buffer_changed() {
    let mut editor = mirrored();
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    let effects = keys(&mut editor, "a");
    let requests = writes(&effects);
    failed(&mut editor, requests.first().expect("a write"));
    assert_eq!(local_text(&editor), "agent");
    assert!(local_modified(&editor));
    assert_eq!(
        local_buffer(&editor).and_then(|b| b.file().fingerprint),
        Some(fingerprint(1))
    );
    // Review agent-protection M-1: the text the failed save left is the agent's, so its next
    // write asks nothing, in either buffer.
    let effects = request(
        &mut editor,
        5,
        write_request("/test/a.rs", Place::Inside, "again\n"),
    );
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    assert_eq!(local_text(&editor), "again");
    assert_eq!(writes(&effects).len(), 1);
}

/// [`mirrored`], without the user's change: `a.rs` is open unchanged in the container (the
/// top left window) and on this machine below it.
fn clean_mirror(overrides: AgentOverride) -> Editor {
    let mut editor = editor_with(overrides);
    connect_mounted(&mut editor);
    let effects = editor.open(vec![local_a()]);
    answer_loads_from(&mut editor, effects, &[(local_a(), "one\ntwo")]);
    keys(&mut editor, ":split<CR>");
    let effects = editor.open(vec![located("/test/a.rs")]);
    answer_loads_from(&mut editor, effects, &[(located("/test/a.rs"), "one\ntwo")]);
    start_agent(&mut editor);
    editor
}

fn writes_allowed() -> AgentOverride {
    AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    }
}

fn local_id(editor: &Editor) -> BufferId {
    local_buffer(editor)
        .map(|b| b.id())
        .expect("the local buffer")
}

/// Tells the editor that the watcher saw the file of `buffer` change to `fingerprint`.
fn file_changed(editor: &mut Editor, buffer: BufferId, fingerprint: Fingerprint) {
    editor.handle(Event::Service(ServiceMessage::FileChanged {
        buffer,
        change: crate::core::event::ExternalChange::Changed(fingerprint),
    }));
}

#[test]
fn an_unchanged_local_buffer_takes_the_agent_s_write_and_raises_no_w11() {
    // Review agent-protection M-1: it kept the old text, and the agent's own save then raised
    // W11 in it.
    let mut editor = clean_mirror(writes_allowed());
    keys(&mut editor, ":set noautoread<CR>");
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    assert_eq!(local_text(&editor), "agent");
    let local = local_id(&editor);
    // Until the save is done, a change of the file is that save.
    file_changed(&mut editor, local, fingerprint(7));
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    written(&mut editor, save);
    assert!(!local_modified(&editor));
    assert_eq!(
        local_buffer(&editor).and_then(|b| b.file().fingerprint),
        Some(fingerprint(2))
    );
    file_changed(&mut editor, local, fingerprint(2));
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    // A change of someone else's still raises W11.
    file_changed(&mut editor, local, fingerprint(9));
    assert!(
        prompt_message(&editor).starts_with("W11:"),
        "{:?}",
        editor.prompt()
    );
}

#[test]
fn a_second_write_while_the_first_is_saved_asks_nothing_of_the_local_buffer() {
    let mut editor = clean_mirror(writes_allowed());
    send_prompt(&mut editor, "go");
    let first = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "first\n"),
    );
    request(
        &mut editor,
        5,
        write_request("/test/a.rs", Place::Inside, "second\n"),
    );
    // The local buffer's change is the agent's first write.
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    assert_eq!(local_text(&editor), "second");
    let requests = writes(&first);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    let effects = written(&mut editor, save);
    // The file holds the first text: the local buffer waits for the second save.
    assert!(local_modified(&editor));
    let local = local_id(&editor);
    file_changed(&mut editor, local, fingerprint(7));
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected the second write, got {requests:?}");
    };
    written(&mut editor, save);
    assert!(!local_modified(&editor));
    assert_eq!(
        local_buffer(&editor).and_then(|b| b.file().fingerprint),
        Some(fingerprint(2))
    );
}

#[test]
fn reads_after_a_write_through_a_mount_get_the_agent_s_text_from_the_local_buffer() {
    // Review agent-protection M-1: with the container's buffer gone, a read got the local
    // buffer's old text.
    let mut editor = clean_mirror(writes_allowed());
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    keys(&mut editor, "<C-w>t:bwipeout<CR><C-w>b");
    assert!(
        editor
            .buffers()
            .all(|b| b.location() != Some(&located("/test/a.rs")))
    );
    let effects = request(&mut editor, 6, read_request("/test/a.rs"));
    assert_eq!(
        replies(&effects),
        [(RequestId::Number(6), Reply::Content("agent\n".into()))]
    );
}

#[test]
fn a_command_that_ends_checks_local_buffers_in_the_container_s_mount() {
    // Review agent-protection M-1: only the container's buffers were checked.
    let mut editor = editor_with(AgentOverride::default());
    connect_mounted(&mut editor);
    let notes = Location::local(path("/home/me/notes.md"));
    let effects = editor.open(vec![local_a()]);
    answer_loads_from(&mut editor, effects, &[(local_a(), "one\ntwo")]);
    keys(&mut editor, ":split<CR>");
    let effects = editor.open(vec![notes.clone()]);
    answer_loads_from(&mut editor, effects, &[(notes.clone(), "notes")]);
    start_agent(&mut editor);
    send_prompt(&mut editor, "go");
    send(
        &mut editor,
        AgentEvent::TerminalStarted {
            session: S,
            terminal: "term-1".into(),
            command: "cargo fmt".into(),
        },
    );
    let effects = send(
        &mut editor,
        AgentEvent::TerminalExited {
            session: S,
            terminal: "term-1".into(),
            status: "exited with code 0".into(),
            truncated: false,
        },
    );
    let checked: Vec<&Location> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::CheckFile { location, .. } => Some(location),
            _ => None,
        })
        .collect();
    assert_eq!(checked, [&local_a()]);
}

/// A turn wrote `/test/a.rs` while its local buffer had no unsaved changes; the save is
/// done and the turn ended. Then the user changed the local buffer.
fn rejecting_under_a_local_change() -> Editor {
    let mut editor = clean_mirror(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    });
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    assert!(
        editor.prompt().is_none(),
        "nothing of the user's is unsaved"
    );
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    // The local buffer took the write, and matches the file.
    assert_eq!(local_text(&editor), "ONE");
    assert!(!local_modified(&editor));
    keys(&mut editor, "<C-w>t<C-w>jx<C-w>b");
    assert_eq!(local_text(&editor), "NE");
    editor
}

#[test]
fn reject_asks_when_the_local_buffer_changed_after_the_turn() {
    let mut editor = rejecting_under_a_local_change();
    let effects = keys(&mut editor, ":Agent reject<CR>");
    assert!(writes(&effects).is_empty());
    assert_eq!(choices(&editor), ["Keep it", "Restore"]);
    keys(&mut editor, "k");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE");
    assert_eq!(local_text(&editor), "NE");
    assert!(transcript(&editor).contains("kept /test/a.rs as it is"));
}

#[test]
fn restoring_under_a_local_change_puts_the_old_text_in_both_buffers() {
    let mut editor = rejecting_under_a_local_change();
    keys(&mut editor, ":Agent reject<CR>");
    let effects = keys(&mut editor, "r");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
    assert_eq!(local_text(&editor), "one\ntwo");
    let requests = writes(&effects);
    let [save] = requests.as_slice() else {
        panic!("expected one write, got {requests:?}");
    };
    written(&mut editor, save);
    assert!(!local_modified(&editor));
    assert!(transcript(&editor).contains("restored /test/a.rs"));
}

/// `new.rs` of the project, as this machine names it.
fn local_new() -> Location {
    Location::local(path("/home/me/app/new.rs"))
}

/// A turn that may write, reviewed on demand, after it wrote `/test/new.rs`, which did not
/// exist, while `new.rs` was open on this machine; the write's save is in `effects`.
fn creating_with_a_local_buffer() -> (Editor, Vec<Effect>) {
    let mut editor = editor_with(AgentOverride {
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    });
    connect_mounted(&mut editor);
    let effects = editor.open(vec![local_new()]);
    answer_loads_from(&mut editor, effects, &[]);
    start_agent(&mut editor);
    send_prompt(&mut editor, "go");
    let effects = request(
        &mut editor,
        4,
        write_request("/test/new.rs", Place::Inside, "x\n"),
    );
    let effects = answer_loads_from(&mut editor, effects, &[]);
    assert_eq!(buffer_text(&editor, "/test/new.rs"), "x");
    assert_eq!(
        editor
            .buffers()
            .find(|b| b.location() == Some(&local_new()))
            .map(|b| b.text().contents()),
        Some("x".to_string())
    );
    (editor, effects)
}

/// Whether a buffer of `location` is listed or holds text: removing one as `:bdelete` does
/// leaves neither.
fn has_buffer(editor: &Editor, location: &Location) -> bool {
    editor.buffers().any(|b| {
        b.location() == Some(location)
            && (b.is_listed() || matches!(b.load_state(), LoadState::Loaded | LoadState::New))
    })
}

#[test]
fn deleting_a_created_file_takes_its_local_buffer_too() {
    // Review agent-protection M-1: the local buffer of the deleted file stayed.
    let (mut editor, effects) = creating_with_a_local_buffer();
    let requests = writes(&effects);
    written(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    let effects = keys(&mut editor, ":Agent reject<CR>");
    let operation = effects
        .iter()
        .find_map(|e| match e {
            Effect::TreeOperation(op) => Some(op.clone()),
            _ => None,
        })
        .expect("a deletion");
    assert!(has_buffer(&editor, &local_new()));
    editor.handle(Event::Service(ServiceMessage::TreeOperationDone {
        operation,
        result: Ok(()),
    }));
    assert!(transcript(&editor).contains("deleted /test/new.rs, which turn 1 created"));
    assert!(!has_buffer(&editor, &located("/test/new.rs")));
    assert!(!has_buffer(&editor, &local_new()));
}

#[test]
fn dropping_a_created_file_that_was_never_saved_takes_its_local_buffer_too() {
    let (mut editor, effects) = creating_with_a_local_buffer();
    let requests = writes(&effects);
    failed(&mut editor, requests.first().expect("a write"));
    end_turn(&mut editor, 1);
    // The local buffer's text is the agent's: nothing is asked.
    let effects = keys(&mut editor, ":Agent reject<CR>");
    assert!(editor.prompt().is_none(), "{:?}", editor.prompt());
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::TreeOperation(_)))
    );
    assert!(transcript(&editor).contains("dropped /test/new.rs, which turn 1 did not save"));
    assert!(!has_buffer(&editor, &located("/test/new.rs")));
    assert!(!has_buffer(&editor, &local_new()));
}

#[test]
fn a_write_asks_once_naming_both_buffers_when_both_have_changes() {
    // Review agent-protection L-2: the local buffer went unmentioned.
    let mut editor = mirrored();
    keys(&mut editor, "<C-w>tx<C-w>b");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ne\ntwo");
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    assert_eq!(choices(&editor), ["Yours", "Agent's"]);
    let message = prompt_message(&editor);
    assert!(
        message.contains(
            "which has unsaved changes of yours in its buffer and in /home/me/app/a.rs on this \
             machine"
        ),
        "{message}"
    );
    assert!(
        message.ends_with("(u in each buffer brings yours back)?"),
        "{message}"
    );
    keys(&mut editor, "a");
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "agent");
    assert_eq!(local_text(&editor), "agent");
}

/// An editor whose only file buffer is `file` on this machine, read as `text` and changed
/// with `x`, with the agent's pane open.
fn local_only(file: &Location, text: &str) -> Editor {
    let mut editor = editor_with(AgentOverride::default());
    connect_mounted(&mut editor);
    let effects = editor.open(vec![file.clone()]);
    answer_loads_from(&mut editor, effects, &[(file.clone(), text)]);
    keys(&mut editor, "x");
    start_agent(&mut editor);
    editor
}

fn read_request(file: &str) -> crate::core::agent::protocol::AgentRequest {
    crate::core::agent::protocol::AgentRequest::ReadFile {
        path: path(file),
        place: Place::Inside,
        line: None,
        limit: None,
    }
}

#[test]
fn reads_through_a_mount_come_from_the_local_buffer() {
    let mut editor = local_only(&local_a(), "one\ntwo");
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    let effects = request(&mut editor, 3, read_request("/test/a.rs"));
    assert_eq!(
        replies(&effects),
        [(RequestId::Number(3), Reply::Content("ne\ntwo\n".into()))]
    );
}

#[test]
fn reads_of_a_file_mounted_on_its_own_never_come_from_the_folder_s_buffer() {
    let env_file = Location::local(path("/home/me/app/.env"));
    let mut editor = local_only(&env_file, "TOKEN=1");
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    let effects = request(&mut editor, 3, read_request("/test/.env"));
    assert!(replies(&effects).is_empty());
    assert!(matches!(
        agent_commands(&effects).as_slice(),
        [AgentCommand::ReadFile { .. }]
    ));
}

#[test]
fn agent_add_on_a_local_file_in_the_mount_sends_its_container_path() {
    let mut editor = local_only(&local_a(), "one\ntwo");
    keys(&mut editor, "<C-w>h:2Agent add<CR>");
    assert_eq!(message_text(&editor), "guru: attached a.rs:2-2");
    keys(&mut editor, "<C-w>l<C-w>j");
    send_prompt(&mut editor, "explain");
    // The local buffer's change holds the prompt up: it is sent anyway.
    let effects = keys(&mut editor, "i");
    match agent_commands(&effects).as_slice() {
        [AgentCommand::Prompt { blocks, .. }] => assert_eq!(
            blocks.get(1),
            Some(&PromptBlock::Resource {
                path: path("/test/a.rs"),
                lines: Some((2, 2)),
                text: "two\n".into(),
            })
        ),
        other => panic!("expected a prompt, got {other:?}"),
    }
}

#[test]
fn agent_add_on_a_file_the_agent_cannot_reach_sends_its_text_with_its_name() {
    let notes = Location::local(path("/home/me/notes.md"));
    let mut editor = local_only(&notes, "my notes");
    keys(&mut editor, "<C-w>h:Agent add<CR>");
    assert_eq!(message_text(&editor), "guru: attached /home/me/notes.md");
    keys(&mut editor, "<C-w>l<C-w>j");
    let effects = send_prompt(&mut editor, "explain");
    match agent_commands(&effects).as_slice() {
        [AgentCommand::Prompt { blocks, .. }] => assert_eq!(
            blocks.get(1),
            Some(&PromptBlock::Text(
                "The file /home/me/notes.md, which you cannot open:\ny notes\n".into()
            ))
        ),
        other => panic!("expected a prompt, got {other:?}"),
    }
}

// -------------------------------------------------------------------------------------------
// Several agents in one project (plan more-agents P6).
// -------------------------------------------------------------------------------------------

const S2: SessionId = SessionId(2);

/// An editor on `/test/a.rs` with two sessions, of `claude` (1) and of `codex` (2), both
/// allowed to write, whose turns are reviewed on demand; the pane shows session 2.
fn two_sessions() -> Editor {
    two_sessions_after(|_| {})
}

/// [`two_sessions`], with `setup` run on the editor before `/test/a.rs` is opened.
fn two_sessions_after(setup: impl FnOnce(&mut Editor)) -> Editor {
    let agent = |name: &str| AgentOverride {
        name: name.into(),
        allow_writes: Some(true),
        review: Some(ReviewPolicy::OnDemand),
        ..AgentOverride::default()
    };
    let mut editor = Editor::new(
        EditorConfig {
            agents: AgentsConfig::new(&[agent("claude"), agent("codex")], &GatewaysConfig::new()),
            ..files_config()
        },
        Arc::new(ManualClock::default()),
    );
    keys(&mut editor, ":cd container://test/test<CR>");
    setup(&mut editor);
    let effects = editor.open(vec![located("/test/a.rs")]);
    answer_loads(&mut editor, effects);
    for (name, session) in [("claude", S), ("codex", S2)] {
        let effects = keys(&mut editor, &format!(":Agent new {name}<CR>"));
        assert!(
            matches!(
                agent_commands(&effects).as_slice(),
                [AgentCommand::Start { session: s, .. }] if *s == session
            ),
            "{effects:?}"
        );
        send(
            &mut editor,
            AgentEvent::Started {
                session,
                info: Box::new(AgentInfo {
                    session_id: format!("s-{session}"),
                    ..AgentInfo::default()
                }),
            },
        );
    }
    editor
}

fn request_of(
    editor: &mut Editor,
    session: SessionId,
    id: i64,
    request: crate::core::agent::protocol::AgentRequest,
) -> Vec<Effect> {
    send(
        editor,
        AgentEvent::Request {
            session,
            id: RequestId::Number(id),
            request: Box::new(request),
        },
    )
}

/// Shows `session` and sends a prompt from it.
fn prompt_in(editor: &mut Editor, session: SessionId) -> Vec<Effect> {
    keys(editor, &format!(":Agent show {session}<CR>"));
    send_prompt(editor, "go")
}

fn end_turn_of(editor: &mut Editor, session: SessionId, turn: u64) -> Vec<Effect> {
    send(
        editor,
        AgentEvent::TurnEnded {
            session,
            turn,
            result: Ok(StopReason::EndTurn),
        },
    )
}

/// The header of `session`, as its transcript's status line shows it.
fn header_of(editor: &Editor, session: SessionId) -> String {
    editor
        .agents
        .session(session)
        .and_then(|s| editor.buffer(s.transcript_buffer))
        .map(|b| b.display_name())
        .unwrap_or_default()
}

fn transcript_of(editor: &Editor, session: SessionId) -> String {
    editor
        .agents
        .session(session)
        .and_then(|s| editor.buffer(s.transcript_buffer))
        .map(|b| b.text().contents())
        .unwrap_or_default()
}

#[test]
fn two_tab_pages_show_two_sessions_and_act_on_their_own() {
    let mut editor = two_sessions();
    assert_eq!(editor.agent_target(), Some(S2));
    keys(&mut editor, ":tabnew<CR>");
    // A new tab page shows no session until asked; `:Agent toggle` opens the one shown last.
    assert_eq!(editor.agent_target(), None);
    keys(&mut editor, ":Agent show 1<CR>");
    assert_eq!(editor.agent_target(), Some(S));
    keys(&mut editor, "<C-w>h");
    assert_eq!(editor.agent_target(), Some(S));
    // The first tab page still shows session 2, and its commands act on it.
    keys(&mut editor, ":tabprevious<CR>");
    keys(&mut editor, "<C-w>h");
    assert_eq!(editor.agent_target(), Some(S2));
    let effects = keys(&mut editor, ":Agent stop<CR>");
    assert_eq!(
        agent_commands(&effects),
        [AgentCommand::Stop { session: S2 }]
    );
    keys(&mut editor, ":tabnext<CR>");
    let effects = keys(&mut editor, ":Agent stop<CR>");
    assert_eq!(
        agent_commands(&effects),
        [AgentCommand::Stop { session: S }]
    );
}

#[test]
fn agent_toggle_in_a_new_tab_page_opens_the_session_shown_last() {
    let mut editor = two_sessions();
    keys(&mut editor, ":Agent show 1<CR>");
    keys(&mut editor, ":tabnew<CR>");
    assert_eq!(editor.window_ids().len(), 1);
    keys(&mut editor, ":Agent toggle<CR>");
    assert_eq!(editor.window_ids().len(), 3);
    assert_eq!(editor.agent_target(), Some(S));
}

#[test]
fn a_pane_window_moved_to_a_new_tab_page_keeps_its_session() {
    let mut editor = two_sessions();
    keys(&mut editor, ":Agent show 1<CR>");
    let tabs = editor.tab_count();
    keys(&mut editor, "<C-w>T");
    assert_eq!(editor.tab_count(), tabs + 1);
    assert_eq!(editor.tab.agent_shown, Some(S));
    keys(&mut editor, ":Agent show 2<CR>");
    keys(&mut editor, ":tabprevious<CR>");
    keys(&mut editor, ":tabnext<CR>");
    assert_eq!(editor.tab.agent_shown, Some(S2));
    keys(&mut editor, ":tabprevious<CR>");
    assert_eq!(editor.tab.agent_shown, Some(S));
}

#[test]
fn agent_show_takes_an_agents_name() {
    let mut editor = two_sessions();
    keys(&mut editor, ":Agent show claude<CR>");
    assert_eq!(editor.agent_target(), Some(S));
    keys(&mut editor, ":Agent show kimi<CR>");
    assert_eq!(message_text(&editor), "guru: no session of agent kimi");
    assert_eq!(editor.agent_target(), Some(S));
    // With two sessions of one agent, its latest.
    keys(&mut editor, ":Agent new codex<CR>");
    keys(&mut editor, ":Agent show claude<CR>");
    keys(&mut editor, ":Agent show codex<CR>");
    assert_eq!(editor.agent_target(), Some(SessionId(3)));
}

#[test]
fn agent_show_reads_a_number_as_a_session_first() {
    // Plan more-agents D25: agent names may be all digits.
    let agent = |name: &str| AgentOverride {
        name: name.into(),
        ..AgentOverride::default()
    };
    let mut editor = Editor::new(
        EditorConfig {
            agents: AgentsConfig::new(&[agent("1"), agent("7")], &GatewaysConfig::new()),
            ..files_config()
        },
        Arc::new(ManualClock::default()),
    );
    keys(&mut editor, ":cd container://test/test<CR>");
    keys(&mut editor, ":Agent new claude<CR>");
    keys(&mut editor, ":Agent new 1<CR>");
    keys(&mut editor, ":Agent new 7<CR>");
    keys(&mut editor, ":Agent show 1<CR>");
    assert_eq!(editor.agent_target(), Some(S));
    // No session 7: the agent named 7.
    keys(&mut editor, ":Agent show 7<CR>");
    assert_eq!(editor.agent_target(), Some(SessionId(3)));
    keys(&mut editor, ":Agent show 9<CR>");
    assert_eq!(message_text(&editor), "guru: no agent session 9");
}

#[test]
fn agent_show_completes_session_numbers_and_agent_names() {
    let mut editor = two_sessions();
    keys(&mut editor, ":Agent show c<Tab>");
    assert_eq!(editor.command_line(), "Agent show claude");
    keys(&mut editor, "<Tab>");
    assert_eq!(editor.command_line(), "Agent show codex");
    keys(&mut editor, "<C-u>Agent show <Tab>");
    assert_eq!(editor.command_line(), "Agent show 1");
}

#[test]
fn the_header_names_other_sessions_that_wait_for_an_answer() {
    let mut editor = two_sessions();
    let _ = editor.handle(Event::Terminal(crate::core::event::TerminalEvent::Resize {
        width: 200,
        height: 50,
    }));
    keys(&mut editor, ":Agent show 2<CR>");
    send_prompt(&mut editor, "go");
    keys(&mut editor, ":tabnew<CR>");
    keys(&mut editor, ":Agent show 1<CR>");
    request_of(&mut editor, S2, 7, permission());
    assert!(editor.prompt().is_some());
    assert_eq!(
        header_of(&editor, S),
        "claude #1: ready · codex #2 waiting for you"
    );
    assert_eq!(header_of(&editor, S2), "codex #2: ● waiting for you");
    keys(&mut editor, "r");
    assert_eq!(header_of(&editor, S), "claude #1: ready");
    assert_eq!(header_of(&editor, S2), "codex #2: ● working");
}

#[test]
fn a_turn_that_ends_out_of_sight_says_so() {
    let mut editor = two_sessions();
    prompt_in(&mut editor, S2);
    keys(&mut editor, ":tabnew<CR>");
    end_turn_of(&mut editor, S2, 1);
    assert_eq!(
        message_text(&editor),
        "codex #2 finished turn 1: :Agent show 2"
    );
    // In view, nothing is said.
    keys(&mut editor, ":Agent show 2<CR>");
    send_prompt(&mut editor, "again");
    keys(&mut editor, ":echo 'x'<CR>");
    end_turn_of(&mut editor, S2, 2);
    assert_ne!(
        message_text(&editor),
        "codex #2 finished turn 2: :Agent show 2"
    );
}

#[test]
fn overlapping_turns_in_one_project_are_noted_in_both_transcripts() {
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    prompt_in(&mut editor, S2);
    assert!(
        transcript_of(&editor, S).contains("codex #2 is also working in this project"),
        "{}",
        transcript_of(&editor, S)
    );
    assert!(transcript_of(&editor, S2).contains("claude #1 is also working in this project"));
}

#[test]
fn turns_in_different_projects_are_not_noted() {
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    keys(&mut editor, ":tabnew<CR>");
    keys(&mut editor, ":tcd container://test/other<CR>");
    keys(&mut editor, ":Agent new codex<CR>");
    send(
        &mut editor,
        AgentEvent::Started {
            session: SessionId(3),
            info: Box::new(AgentInfo::default()),
        },
    );
    prompt_in(&mut editor, SessionId(3));
    assert!(!transcript_of(&editor, S).contains("also working"));
    assert!(!transcript_of(&editor, SessionId(3)).contains("also working"));
}

/// Session 1's write of `a.rs`, whose save failed: its change is unsaved, and its own.
fn with_a_failed_change_of_session_1() -> Editor {
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    prompt_in(&mut editor, S2);
    let effects = request_of(
        &mut editor,
        S,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    let requests = writes(&effects);
    failed(&mut editor, requests.first().expect("a write"));
    dismiss_output(&mut editor);
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE");
    editor
}

/// Ends the "Press ENTER" prompt of the messages a failed save shows, if it is shown: agent
/// questions wait for it.
fn dismiss_output(editor: &mut Editor) {
    if editor.output.is_some() {
        keys(editor, "<CR>");
    }
}

#[test]
fn a_write_over_another_sessions_unsaved_change_asks_and_names_it() {
    // Plan more-agents D17: before, any agent's unsaved change was every agent's.
    let mut editor = with_a_failed_change_of_session_1();
    let effects = request_of(
        &mut editor,
        S2,
        5,
        write_request("/test/a.rs", Place::Inside, "two\n"),
    );
    assert!(writes(&effects).is_empty());
    assert_eq!(choices(&editor), ["Theirs", "Agent's"]);
    let message = prompt_message(&editor);
    assert!(
        message.contains(
            "Agent codex (session 2) wrote /test/a.rs, which has unsaved changes of claude #1's"
        ),
        "{message}"
    );
    let effects = keys(&mut editor, "t");
    assert!(matches!(
        replies(&effects).as_slice(),
        [(RequestId::Number(5), Reply::Error(_))]
    ));
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE");
    // The session's own change asks nothing.
    let effects = request_of(
        &mut editor,
        S,
        6,
        write_request("/test/a.rs", Place::Inside, "ONE\nTWO\n"),
    );
    assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
    assert_eq!(writes(&effects).len(), 1);
}

#[test]
fn a_sessions_change_edited_or_undone_by_the_user_is_the_users() {
    // Plan more-agents D24: an edit, or an undo of the session's second write, which leaves
    // its first unsaved.
    for edit in ["x", "u"] {
        let mut editor = with_a_failed_change_of_session_1();
        let effects = request_of(
            &mut editor,
            S,
            5,
            write_request("/test/a.rs", Place::Inside, "ONE\nTWO\n"),
        );
        failed(&mut editor, writes(&effects).first().expect("a write"));
        dismiss_output(&mut editor);
        let window = editor
            .window_ids()
            .into_iter()
            .find(|&w| {
                editor
                    .window_by_id(w)
                    .and_then(|w| editor.buffer(w.buffer()))
                    .is_some_and(|b| b.location() == Some(&located("/test/a.rs")))
            })
            .expect("the file's window");
        editor.enter_window(window);
        keys(&mut editor, edit);
        let effects = request_of(
            &mut editor,
            S,
            6,
            write_request("/test/a.rs", Place::Inside, "agent\n"),
        );
        assert!(writes(&effects).is_empty(), "{edit}");
        assert_eq!(choices(&editor), ["Yours", "Agent's"], "{edit}");
        assert!(
            prompt_message(&editor).contains("unsaved changes of yours"),
            "{edit}"
        );
    }
}

#[test]
fn a_write_waits_for_another_sessions_save_of_the_file() {
    for save_succeeds in [true, false] {
        let mut editor = two_sessions();
        prompt_in(&mut editor, S);
        prompt_in(&mut editor, S2);
        let effects = request_of(
            &mut editor,
            S,
            4,
            write_request("/test/a.rs", Place::Inside, "ONE\n"),
        );
        let requests = writes(&effects);
        let save = requests.first().expect("a write").clone();
        // Session 2 writes while session 1's save runs: nothing happens yet.
        let effects = request_of(
            &mut editor,
            S2,
            5,
            write_request("/test/a.rs", Place::Inside, "two\n"),
        );
        assert!(writes(&effects).is_empty());
        assert!(editor.prompt().is_none());
        assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE");
        if save_succeeds {
            let effects = written(&mut editor, &save);
            // Then it goes on, as any write does.
            assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
            assert_eq!(buffer_text(&editor, "/test/a.rs"), "two");
            assert_eq!(writes(&effects).len(), 1);
        } else {
            failed(&mut editor, &save);
            dismiss_output(&mut editor);
            // Session 1's change is still unsaved: the write asks.
            assert_eq!(choices(&editor), ["Theirs", "Agent's"]);
            assert!(prompt_message(&editor).contains("claude #1's"));
        }
    }
}

#[test]
fn a_write_over_a_mirror_holding_another_sessions_unsaved_text_asks_and_names_it() {
    // Plan more-agents D17 and D24: the text session 1's failed save left in the file's buffer
    // on this machine is session 1's, also once the container's buffer is read again.
    let mut editor = two_sessions_after(|editor| {
        connect_mounted(editor);
        let effects = editor.open(vec![local_a()]);
        answer_loads_from(editor, effects, &[(local_a(), "one\ntwo")]);
        keys(editor, ":split<CR>");
    });
    prompt_in(&mut editor, S);
    prompt_in(&mut editor, S2);
    let effects = request_of(
        &mut editor,
        S,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    failed(&mut editor, writes(&effects).first().expect("a write"));
    dismiss_output(&mut editor);
    assert_eq!(local_text(&editor), "ONE");
    // The user reads the container's buffer again: only the mirror holds session 1's text.
    let window = editor
        .window_ids()
        .into_iter()
        .find(|&w| {
            editor
                .window_by_id(w)
                .and_then(|w| editor.buffer(w.buffer()))
                .is_some_and(|b| b.location() == Some(&located("/test/a.rs")))
        })
        .expect("a window on the container's buffer");
    assert!(editor.enter_window(window));
    let effects = keys(&mut editor, ":e!<CR>");
    answer_loads_from(&mut editor, effects, &[(located("/test/a.rs"), "one\ntwo")]);
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
    assert_eq!(local_text(&editor), "ONE");
    let effects = request_of(
        &mut editor,
        S2,
        5,
        write_request("/test/a.rs", Place::Inside, "two\n"),
    );
    assert!(writes(&effects).is_empty());
    assert_eq!(choices(&editor), ["Theirs", "Agent's"]);
    let message = prompt_message(&editor);
    assert!(
        message.contains(
            "wrote /test/a.rs, which is open on this machine as /home/me/app/a.rs, with unsaved \
             changes of claude #1's"
        ),
        "{message}"
    );
    keys(&mut editor, "t");
    assert_eq!(local_text(&editor), "ONE");
    // Session 1 writing again asks nothing: the text there is its own.
    let effects = request_of(
        &mut editor,
        S,
        6,
        write_request("/test/a.rs", Place::Inside, "ONE\nMORE\n"),
    );
    assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
    assert_eq!(writes(&effects).len(), 1);
}

#[test]
fn review_tab_page_names_show_control_characters_visibly() {
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    let effects = request_of(
        &mut editor,
        S,
        4,
        write_request("/test/b\x1b[2Jc.rs", Place::Inside, "new\n"),
    );
    let effects = answer_loads(&mut editor, effects);
    written(&mut editor, writes(&effects).first().expect("a write"));
    end_turn_of(&mut editor, S, 1);
    keys(&mut editor, ":Agent show 1<CR>");
    keys(&mut editor, ":Agent review<CR>");
    let names: Vec<String> = editor
        .buffers()
        .filter(|b| b.kind() == BufferKind::DiffBase)
        .map(|b| b.display_name())
        .collect();
    assert_eq!(names, ["[before claude #1 turn 1] b^[[2Jc.rs"]);
}

#[test]
fn rejecting_a_turn_after_another_session_wrote_the_file_asks_and_names_it() {
    for restore in [false, true] {
        let mut editor = two_sessions();
        prompt_in(&mut editor, S);
        prompt_in(&mut editor, S2);
        let effects = request_of(
            &mut editor,
            S,
            4,
            write_request("/test/a.rs", Place::Inside, "ONE\n"),
        );
        written(&mut editor, writes(&effects).first().expect("a write"));
        let effects = request_of(
            &mut editor,
            S2,
            5,
            write_request("/test/a.rs", Place::Inside, "ONE\nTWO\n"),
        );
        written(&mut editor, writes(&effects).first().expect("a write"));
        assert!(
            transcript_of(&editor, S)
                .contains("codex #2 wrote /test/a.rs, which your turn 1 changed")
        );
        assert!(
            transcript_of(&editor, S2).contains("/test/a.rs was changed by turn 1 of claude #1")
        );
        end_turn_of(&mut editor, S, 1);
        end_turn_of(&mut editor, S2, 1);
        keys(&mut editor, ":Agent show 1<CR>");
        keys(&mut editor, ":Agent reject<CR>");
        assert_eq!(choices(&editor), ["Keep it", "Restore"]);
        let message = prompt_message(&editor);
        assert!(
            message.contains(
                "/test/a.rs changed after the agent wrote it in turn 1; codex #2 wrote it since."
            ),
            "{message}"
        );
        if restore {
            let effects = keys(&mut editor, "r");
            assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
            assert_eq!(writes(&effects).len(), 1);
        } else {
            keys(&mut editor, "k");
            assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE\nTWO");
        }
    }
}

#[test]
fn review_tab_pages_are_named_after_the_session_and_reused() {
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    prompt_in(&mut editor, S2);
    for (session, id, content) in [(S, 4, "ONE\n"), (S2, 5, "ONE\nTWO\n")] {
        let effects = request_of(
            &mut editor,
            session,
            id,
            write_request("/test/a.rs", Place::Inside, content),
        );
        written(&mut editor, writes(&effects).first().expect("a write"));
    }
    end_turn_of(&mut editor, S, 1);
    end_turn_of(&mut editor, S2, 1);
    let tabs = editor.tab_count();
    keys(&mut editor, ":Agent show 1<CR>");
    keys(&mut editor, ":Agent review<CR>");
    keys(&mut editor, ":Agent show 2<CR>");
    keys(&mut editor, ":Agent review<CR>");
    assert_eq!(editor.tab_count(), tabs + 2);
    let names: Vec<String> = editor
        .buffers()
        .filter(|b| b.kind() == BufferKind::DiffBase)
        .map(|b| b.display_name())
        .collect();
    assert!(
        names.contains(&"[before claude #1 turn 1] a.rs".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"[before codex #2 turn 1] a.rs".to_string()),
        "{names:?}"
    );
    // A second review goes to the open tab page.
    keys(&mut editor, ":tabfirst<CR>");
    keys(&mut editor, ":Agent show 1<CR>");
    keys(&mut editor, ":Agent review<CR>");
    assert_eq!(editor.tab_count(), tabs + 2);
    assert!(
        editor
            .window_ids()
            .into_iter()
            .filter_map(|w| editor.window_by_id(w))
            .filter_map(|w| editor.buffer(w.buffer()))
            .any(|b| b.display_name() == "[before claude #1 turn 1] a.rs")
    );
    assert_eq!(
        editor
            .buffers()
            .filter(|b| b.kind() == BufferKind::DiffBase)
            .count(),
        2
    );
}

#[test]
fn agent_sessions_lists_turns_to_review() {
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    let effects = request_of(
        &mut editor,
        S,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    written(&mut editor, writes(&effects).first().expect("a write"));
    end_turn_of(&mut editor, S, 1);
    let effects = keys(&mut editor, ":Agent sessions<CR>");
    let items = picker_items(&effects);
    let texts: Vec<&str> = items.iter().map(|i| i.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "1: claude (ready, 1 turn to review) in container://test/test",
            "2: codex (ready) in container://test/test"
        ]
    );
}

// -------------------------------------------------------------------------------------------
// Review more-agents (code_reviews/more-agents.md).
// -------------------------------------------------------------------------------------------

#[test]
fn taking_the_agents_write_waits_for_a_save_of_another_session_that_started_since() {
    // M-1: answering the question wrote the buffer while session 1's save of it ran.
    for save_succeeds in [true, false] {
        let mut editor = with_a_failed_change_of_session_1();
        request_of(
            &mut editor,
            S2,
            5,
            write_request("/test/a.rs", Place::Inside, "two\n"),
        );
        assert_eq!(choices(&editor), ["Theirs", "Agent's"]);
        // While the question waits, session 1 writes again, and its save starts.
        let effects = request_of(
            &mut editor,
            S,
            6,
            write_request("/test/a.rs", Place::Inside, "ONE\nMORE\n"),
        );
        let save = writes(&effects).first().expect("a write").clone();
        let effects = keys(&mut editor, "a");
        assert!(writes(&effects).is_empty(), "the write waits for the save");
        assert!(replies(&effects).is_empty());
        assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE\nMORE");
        if save_succeeds {
            let effects = written(&mut editor, &save);
            // Nothing of session 1's is unsaved any more: the write goes on.
            assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
            assert_eq!(buffer_text(&editor, "/test/a.rs"), "two");
            assert_eq!(writes(&effects).len(), 1);
        } else {
            failed(&mut editor, &save);
            dismiss_output(&mut editor);
            // The change the failed save left is asked about, as a new one.
            assert_eq!(choices(&editor), ["Theirs", "Agent's"]);
            assert!(prompt_message(&editor).contains("claude #1's"));
            assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE\nMORE");
        }
    }
}

#[test]
fn a_restore_waits_for_a_save_of_another_session_of_the_file() {
    // M-1: rejecting a turn put the old text into the buffer while session 2's save ran.
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    prompt_in(&mut editor, S2);
    let effects = request_of(
        &mut editor,
        S,
        4,
        write_request("/test/a.rs", Place::Inside, "ONE\n"),
    );
    written(&mut editor, writes(&effects).first().expect("a write"));
    end_turn_of(&mut editor, S, 1);
    let effects = request_of(
        &mut editor,
        S2,
        5,
        write_request("/test/a.rs", Place::Inside, "ONE\nTWO\n"),
    );
    let save = writes(&effects).first().expect("a write").clone();
    keys(&mut editor, ":Agent show 1<CR>");
    keys(&mut editor, ":Agent reject<CR>");
    assert_eq!(choices(&editor), ["Keep it", "Restore"]);
    let effects = keys(&mut editor, "r");
    assert!(
        writes(&effects).is_empty(),
        "the restore waits for the save"
    );
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "ONE\nTWO");
    let effects = written(&mut editor, &save);
    assert_eq!(buffer_text(&editor, "/test/a.rs"), "one\ntwo");
    assert_eq!(writes(&effects).len(), 1);
    assert!(editor.prompt().is_none(), "{:?}", choices(&editor));
}

#[test]
fn keeping_another_sessions_changes_says_whose_they_are() {
    // M-1: the note said they were the user's.
    let mut editor = with_a_failed_change_of_session_1();
    request_of(
        &mut editor,
        S2,
        5,
        write_request("/test/a.rs", Place::Inside, "two\n"),
    );
    let effects = keys(&mut editor, "t");
    let transcript = transcript_of(&editor, S2);
    assert!(
        transcript.contains("you kept the unsaved changes of claude #1 in /test/a.rs"),
        "{transcript}"
    );
    assert!(!transcript.contains("you kept your unsaved changes"));
    match replies(&effects).as_slice() {
        [(RequestId::Number(5), Reply::Error(error))] => {
            assert!(error.contains("another agent's session"), "{error}");
        }
        other => panic!("expected the write's refusal, got {other:?}"),
    }
}

#[test]
fn keeping_the_users_changes_still_says_they_are_yours() {
    let mut editor = ready_with(AgentOverride {
        allow_writes: Some(true),
        ..AgentOverride::default()
    });
    keys(&mut editor, "<C-w>hx<C-w>l<C-w>j");
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    request(
        &mut editor,
        4,
        write_request("/test/a.rs", Place::Inside, "agent\n"),
    );
    assert_eq!(choices(&editor), ["Yours", "Agent's"]);
    keys(&mut editor, "y");
    assert!(transcript(&editor).contains("you kept your unsaved changes of /test/a.rs"));
}

#[test]
fn an_agents_sign_in_descriptions_cannot_add_lines_to_the_question() {
    // M-2: a line break in a description started a line that looked like another choice.
    let mut editor = ready();
    needs_sign_in(
        &mut editor,
        vec![AuthMethod {
            description: Some("ok\n2: Safe option\u{1b}[2J\u{202e}".into()),
            ..terminal_method()
        }],
    );
    let message = prompt_message(&editor);
    assert_eq!(message.lines().count(), 2, "{message}");
    assert!(
        message.contains("ok^J2: Safe option^[[2J<202e>"),
        "{message}"
    );
    assert_eq!(choices(&editor), ["Later", "1 Log in"]);
}

#[test]
fn the_question_about_a_local_buffer_shows_its_name_visibly() {
    // M-2: the local buffer's name went into the question as it was.
    let file = Location::local(path("/home/me/app/b\u{1b}[2Jc.rs"));
    let mut editor = local_only(&file, "one");
    send_prompt(&mut editor, "go");
    keys(&mut editor, "i");
    request(
        &mut editor,
        3,
        write_request("/test/b\u{1b}[2Jc.rs", Place::Inside, "agent\n"),
    );
    // The write is allowed once; then the file is read in the container.
    let effects = keys(&mut editor, "a");
    answer_loads_from(
        &mut editor,
        effects,
        &[(located("/test/b\u{1b}[2Jc.rs"), "one")],
    );
    assert_eq!(choices(&editor), ["Yours", "Agent's"]);
    let message = prompt_message(&editor);
    assert!(!message.contains('\u{1b}'), "{message:?}");
    assert!(
        message.contains("which is open on this machine as /home/me/app/b^[[2Jc.rs"),
        "{message}"
    );
}

#[test]
fn agent_commands_without_a_session_point_to_the_picker() {
    // L-1: they pointed to `:Agent new`, which now needs an agent.
    let mut editor = editor_with(AgentOverride::default());
    for command in [":Agent send<CR>", ":Agent sessions<CR>"] {
        keys(&mut editor, command);
        assert_eq!(
            message_text(&editor),
            "guru: no agent session; :Agent agents picks an agent to start",
            "{command}"
        );
    }
}

#[test]
fn files_of_one_turn_named_alike_each_get_their_review_tab_page() {
    // L-4: a tab is shown as a space, so `a\tb.rs` and `a b.rs` have one name, and the second
    // file's review went to the first's tab page.
    let mut editor = two_sessions();
    prompt_in(&mut editor, S);
    for (id, file) in [(4, "/test/a\tb.rs"), (5, "/test/a b.rs")] {
        let effects = request_of(
            &mut editor,
            S,
            id,
            write_request(file, Place::Inside, "new\n"),
        );
        let effects = answer_loads(&mut editor, effects);
        written(&mut editor, writes(&effects).first().expect("a write"));
    }
    end_turn_of(&mut editor, S, 1);
    let tabs = editor.tab_count();
    keys(&mut editor, ":Agent show 1<CR>");
    keys(&mut editor, ":Agent review<CR>");
    assert_eq!(editor.tab_count(), tabs + 2);
    let bases = |editor: &Editor| {
        editor
            .buffers()
            .filter(|b| b.kind() == BufferKind::DiffBase)
            .count()
    };
    assert_eq!(bases(&editor), 2);
    // Reviewing again goes to the open tab pages.
    keys(&mut editor, ":Agent show 1<CR>");
    keys(&mut editor, ":Agent review<CR>");
    assert_eq!(editor.tab_count(), tabs + 2);
    assert_eq!(bases(&editor), 2);
}
