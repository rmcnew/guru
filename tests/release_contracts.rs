//! Release builds compile contracts out (design D34, AGENTS.md §7.1): a call that violates a
//! precondition must not panic, and the function's own check must handle the input and log the
//! violation.
//!
//! Run with `cargo test --release --test release_contracts`. In debug builds the contracts
//! panic by design, so this file compiles to no tests there.
#![cfg(not(debug_assertions))]

use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

use guru::core::buffer::{Buffer, BufferId, Revision};
use guru::core::event::JournalRecord;
use guru::core::keymap::{
    Key, KeyInput, Keymaps, MapDefinition, MapLookup, MapMode, MapOrigin, MapRhs, ModeSet,
};
use guru::core::options::{OptionContext, OptionId, OptionStore};
use guru::core::search::SearchTexts;
use guru::core::text::{ByteIdx, CharIdx, Edit, LineIdx, Text, TextError, Transaction};
use guru::env::{
    AgentEnvs, CommandSpec, EnvErrorKind, EnvHandle, EnvId, EnvPath, EnvResolver, LocalEnv,
};
use guru::persist::format::{FormatError, encode_record};
use tracing::subscriber::DefaultGuard;

/// Collects what the log subscriber writes.
#[derive(Debug, Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Captured {
    fn text(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Sends this thread's log to `self` until the guard is dropped.
    fn install(&self) -> DefaultGuard {
        let sink = self.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || sink.clone())
            .finish();
        tracing::subscriber::set_default(subscriber)
    }

    /// Asserts that one contract violation in `function` was logged, and clears the log.
    fn take_violation(&self, function: &str) {
        let text = self.text();
        assert!(
            text.contains("contract violation") && text.contains(function),
            "expected a logged violation in {function}, got: {text:?}"
        );
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

impl Write for Captured {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn text_conversions_return_errors_and_log_violations() {
    let log = Captured::default();
    let _guard = log.install();
    let text = Text::from("abc");
    assert_eq!(
        text.byte_to_char(ByteIdx::new(10)),
        Err(TextError::ByteOutOfBounds { offset: 10, len: 3 })
    );
    log.take_violation("Text::byte_to_char");
    assert_eq!(
        text.char_to_byte(CharIdx::new(10)),
        Err(TextError::CharOutOfBounds { index: 10, len: 3 })
    );
    log.take_violation("Text::char_to_byte");
    assert_eq!(
        text.byte_to_line(ByteIdx::new(10)),
        Err(TextError::ByteOutOfBounds { offset: 10, len: 3 })
    );
    log.take_violation("Text::byte_to_line");
    assert_eq!(
        text.line_to_byte(LineIdx::new(5)),
        Err(TextError::LineOutOfBounds { line: 5, count: 1 })
    );
    log.take_violation("Text::line_to_byte");
    assert_eq!(
        text.byte_to_position(ByteIdx::new(10)),
        Err(TextError::ByteOutOfBounds { offset: 10, len: 3 })
    );
    log.take_violation("Text::byte_to_position");
}

#[test]
fn an_empty_gateway_key_gives_no_variables_and_is_logged() {
    // Plan more-agents §6.7: the configuration gives no agent an empty key.
    use guru::core::agent::gateway::{Gateway, GatewayStyle, variables};
    let log = Captured::default();
    let _guard = log.install();
    assert_eq!(
        variables(Gateway::OpenRouter, GatewayStyle::Anthropic, "", Some("m")),
        Vec::<(String, String)>::new()
    );
    log.take_violation("gateway::variables");
}

#[test]
fn an_lsp_position_outside_the_text_is_clamped_and_logged() {
    use guru::core::lsp::position::{PositionEncoding, to_lsp};
    use guru::core::text::{ByteCol, Position};
    let log = Captured::default();
    let _guard = log.install();
    let text = Text::from("ab\ncd");
    for encoding in [PositionEncoding::Utf8, PositionEncoding::Utf16] {
        let lsp = to_lsp(
            &text,
            Position::new(LineIdx::new(9), ByteCol::new(9)),
            encoding,
        );
        assert_eq!((lsp.line, lsp.character), (1, 2));
        log.take_violation("to_lsp");
    }
}

#[test]
fn malformed_transactions_change_nothing_and_log_violations() {
    let log = Captured::default();
    let _guard = log.install();
    let outside = || Transaction::new(vec![Edit::new(ByteIdx::new(10)..ByteIdx::new(12), "x")]);
    let mut text = Text::from("abc");
    assert!(matches!(
        text.apply(&outside()),
        Err(TextError::MalformedTransaction { .. })
    ));
    assert_eq!(text.contents(), "abc");
    log.take_violation("Text::apply");
    let mut buffer = Buffer::new(BufferId::default(), None);
    let revision = buffer.revision();
    assert!(matches!(
        buffer.apply(&outside()),
        Err(TextError::MalformedTransaction { .. })
    ));
    assert_eq!(buffer.revision(), revision);
    log.take_violation("Buffer::apply");
}

#[test]
fn a_search_text_inside_a_character_is_the_whole_text_and_logged() {
    let log = Captured::default();
    let _guard = log.install();
    let mut texts = SearchTexts::default();
    let text = Text::from("é\nx");
    // The haystack says where it starts, so no match found in it is shifted.
    let haystack = texts.get_from(BufferId::default(), Revision::default(), &text, 1);
    assert_eq!((haystack.text(), haystack.base()), ("é\nx", 0));
    log.take_violation("SearchTexts::get_from");
}

#[test]
fn keys_looked_up_not_canonical_are_made_canonical_and_logged()
-> Result<(), Box<dyn std::error::Error>> {
    let log = Captured::default();
    let _guard = log.install();
    let mut keymaps = Keymaps::default();
    keymaps.define(MapDefinition {
        modes: ModeSet::of(MapMode::Insert),
        lhs: vec![KeyInput::key(Key::Tab)],
        rhs: MapRhs::Keys(vec![KeyInput::char('x')]),
        remap: true,
        nowait: false,
        unique: false,
        origin: MapOrigin::Command,
    })?;
    assert!(matches!(
        keymaps.lookup(MapMode::Insert, &[KeyInput::char('\t')], false),
        MapLookup::Match { len: 1, .. }
    ));
    log.take_violation("Keymaps::lookup");
    Ok(())
}

#[test]
fn option_reads_of_the_wrong_kind_answer_and_log_violations() {
    let log = Captured::default();
    let _guard = log.install();
    let store = OptionStore::default();
    // Reading a boolean option as a number violates a contract; the body still answers.
    assert_eq!(store.number(OptionId::Wrap, OptionContext::default()), 0);
    log.take_violation("OptionStore::number");
    assert!(!store.flag(OptionId::TabStop, OptionContext::default()));
    log.take_violation("OptionStore::flag");
}

#[tokio::test]
async fn environment_calls_return_errors_and_log_violations()
-> Result<(), Box<dyn std::error::Error>> {
    let log = Captured::default();
    let _guard = log.install();
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("f");
    std::fs::write(&file, "data")?;
    let env = EnvHandle::new(Arc::new(LocalEnv::new()));
    let path = EnvPath::from_local(&file)?;

    let error = env.read_to_end(&path, 0).await.err();
    assert_eq!(error.map(|e| e.kind()), Some(EnvErrorKind::InvalidInput));
    log.take_violation("EnvHandle::read_to_end");

    let error = env.spawn(&CommandSpec::new("")).await.err();
    assert_eq!(error.map(|e| e.kind()), Some(EnvErrorKind::InvalidInput));
    log.take_violation("EnvHandle::spawn");

    // Review M7 M-4: the terminal's command had no release-build check.
    let error = env.terminal_command(&CommandSpec::new("")).err();
    assert_eq!(error.map(|e| e.kind()), Some(EnvErrorKind::InvalidInput));
    log.take_violation("EnvHandle::terminal_command");

    // The largest limit cannot overflow the length check.
    assert_eq!(env.read_to_end(&path, usize::MAX).await?, b"data");
    Ok(())
}

#[test]
fn a_journal_record_numbered_zero_is_refused_and_logged() {
    let log = Captured::default();
    let _guard = log.install();
    let mut out = Vec::new();
    let record = JournalRecord {
        seq: 0,
        transaction: Transaction::single(Edit::insert(ByteIdx::new(0), "x")),
    };
    // Replay would skip a record numbered 0, losing the edit without a word.
    assert!(matches!(
        encode_record(&mut out, &record),
        Err(FormatError::Sequence)
    ));
    assert!(out.is_empty());
    log.take_violation("format::encode_record");
}

#[test]
fn diff_queries_about_buffers_not_compared_answer_safely_and_log() {
    use guru::core::diff::{DiffOptions, DiffView, LineStatus, compare_lines};
    let log = Captured::default();
    let _guard = log.install();
    let comparison = compare_lines(&[vec!["a", "b"], vec!["a", "c"]], &DiffOptions::default())
        .expect("compares");
    assert_eq!(comparison.corresponding(0, 5, 2), 0);
    log.take_violation("Comparison::corresponding");
    assert_eq!(comparison.align_top(4, 1, 2, 0), (1, 0));
    log.take_violation("Comparison::align_top");
    let view = DiffView::new(&comparison, 2, Vec::new());
    log.take_violation("DiffView::new");
    assert_eq!(view.status(1), LineStatus::Same);
    assert_eq!(view.filler_above(1), 0);
}

#[test]
fn devcontainer_paths_outside_the_project_are_refused_and_logged()
-> Result<(), Box<dyn std::error::Error>> {
    use guru::core::devcontainer::{
        DevcontainerConfig, DevcontainerProject, workspace_in_container,
    };
    let log = Captured::default();
    let _guard = log.install();
    let root = EnvPath::new("/src/app")?;
    let inside = DevcontainerConfig::new(root.join(b".devcontainer.json")?, None);
    // No project is offered whose configuration or start lies outside it.
    assert_eq!(
        DevcontainerProject::new(root.clone(), root.clone(), Vec::new()),
        None
    );
    log.take_violation("DevcontainerProject::new");
    let outside_start = EnvPath::new("/src/application")?;
    assert_eq!(
        DevcontainerProject::new(root.clone(), outside_start.clone(), vec![inside]),
        None
    );
    log.take_violation("DevcontainerProject::new");
    let elsewhere = DevcontainerConfig::new(EnvPath::new("/etc/devcontainer.json")?, None);
    assert_eq!(
        DevcontainerProject::new(root.clone(), root.clone(), vec![elsewhere]),
        None
    );
    log.take_violation("DevcontainerProject::new");
    // A path that begins with the root's components can still climb out of it with `..`.
    let climbing = DevcontainerConfig::new(
        EnvPath::new("/src/app/.devcontainer/../../../etc/devcontainer.json")?,
        None,
    );
    assert_eq!(
        DevcontainerProject::new(root.clone(), root.clone(), vec![climbing]),
        None
    );
    log.take_violation("DevcontainerProject::new");
    let inside = DevcontainerConfig::new(root.join(b".devcontainer.json")?, None);
    let climbing_start = EnvPath::new("/src/app/a/../../../etc")?;
    assert_eq!(
        DevcontainerProject::new(root.clone(), climbing_start, vec![inside.clone()]),
        None
    );
    log.take_violation("DevcontainerProject::new");
    let parent_root = EnvPath::new("/src/app/..")?;
    assert_eq!(
        DevcontainerProject::new(parent_root.clone(), parent_root, vec![inside]),
        None
    );
    log.take_violation("DevcontainerProject::new");
    // guru then opens the workspace folder itself.
    let workspace = EnvPath::new("/workspaces/app")?;
    assert_eq!(
        workspace_in_container(&workspace, &root, &outside_start),
        None
    );
    log.take_violation("workspace_in_container");
    Ok(())
}

/// A resolver with a bug below the core: it gives the local machine for every environment.
#[derive(Debug)]
struct LocalForAll;

impl EnvResolver for LocalForAll {
    fn resolve(&self, _: EnvId) -> Option<EnvHandle> {
        Some(EnvHandle::new(Arc::new(LocalEnv::new())))
    }
}

fn agent_host() -> Result<guru::core::agent::placement::AgentHost, Box<dyn std::error::Error>> {
    Ok("ssh://build-01".parse::<EnvId>()?.try_into()?)
}

/// Plan agent-protection E3: an agent's environment is never the local one.
#[test]
fn a_local_environment_for_an_agent_is_refused_and_logged() -> Result<(), Box<dyn std::error::Error>>
{
    let log = Captured::default();
    let _guard = log.install();
    let envs = AgentEnvs::new(Arc::new(LocalForAll));
    assert!(envs.resolve(&agent_host()?).is_none());
    log.take_violation("AgentEnvs::resolve");
    Ok(())
}

/// Plan agent-protection E3 and E5: the ACP service starts nothing in the local environment.
#[tokio::test]
async fn a_local_environment_given_to_the_acp_service_is_refused_and_logged()
-> Result<(), Box<dyn std::error::Error>> {
    use guru::core::agent::config::AgentConfig;
    use guru::core::agent::protocol::{AgentCommand, AgentEvent, SessionId, StartRequest};
    use guru::core::event::ServiceMessage;

    let log = Captured::default();
    let _guard = log.install();
    let dir = tempfile::tempdir()?;
    let marker = dir.path().join("started");
    let script = format!("touch '{}'", marker.display());
    let config = AgentConfig::new("fake", "sh", &["-c", &script]);
    let (tx, mut events) = tokio::sync::mpsc::channel(16);
    let cancel = tokio_util::sync::CancellationToken::new();
    let (service, task) = guru::acp::AcpService::start(
        AgentEnvs::new(Arc::new(LocalForAll)),
        guru::core::agent::placement::LocalDirs::default(),
        tx,
        cancel.clone(),
    );
    let start = StartRequest {
        config: Arc::new(config),
        env: agent_host()?,
        root: EnvPath::from_local(dir.path())?,
        resume: None,
        acknowledged: None,
    };
    let sent = service.send(AgentCommand::Start {
        session: SessionId(1),
        start: Box::new(start),
    });
    assert!(sent.is_ok(), "the service takes the command");
    let error = loop {
        let message = tokio::time::timeout(std::time::Duration::from_secs(30), events.recv())
            .await?
            .ok_or("the service ended")?;
        if let ServiceMessage::Agent(event) = message
            && let AgentEvent::StartFailed { error, .. } = *event
        {
            break error;
        }
    };
    assert!(
        error.ends_with(": the agent's environment is not available"),
        "{error}"
    );
    assert!(!marker.exists(), "the agent's program never ran");
    log.take_violation("AgentEnvs::resolve");
    cancel.cancel();
    task.await?;
    Ok(())
}

/// Plan agent-protection E7: an agent's sign-in never runs in the local environment.
#[test]
fn a_local_agent_sign_in_is_refused_and_logged() -> Result<(), Box<dyn std::error::Error>> {
    use guru::core::event::{ShellJob, ShellMode, ShellOrigin, check_shell_job};

    let log = Captured::default();
    let _guard = log.install();
    let job = ShellJob {
        id: 1,
        env: EnvId::Local,
        cwd: None,
        shell: "sh".into(),
        command: Some("agent --login".into()),
        mode: ShellMode::Terminal { prompt: true },
        environment: Vec::new(),
        origin: ShellOrigin::AgentSignIn(agent_host()?),
    };
    assert_eq!(
        check_shell_job(&job),
        Err("guru: an agent's sign-in runs only where the agent runs".to_string())
    );
    log.take_violation("check_shell_job");
    Ok(())
}

/// An environment with a bug: it claims to be a container but reports the local machine's
/// facts.
#[derive(Debug)]
struct ClaimsContainer(LocalEnv);

impl guru::env::Environment for ClaimsContainer {
    fn id(&self) -> EnvId {
        "container://claimed"
            .parse()
            .unwrap_or_else(|_| self.0.id())
    }

    fn read_stream<'a>(
        &'a self,
        path: &'a EnvPath,
    ) -> futures::future::BoxFuture<'a, Result<guru::env::ByteStream, guru::env::EnvError>> {
        self.0.read_stream(path)
    }

    fn stat<'a>(
        &'a self,
        path: &'a EnvPath,
    ) -> futures::future::BoxFuture<'a, Result<guru::env::FileStat, guru::env::EnvError>> {
        self.0.stat(path)
    }

    fn read_dir<'a>(
        &'a self,
        path: &'a EnvPath,
    ) -> futures::future::BoxFuture<'a, Result<Vec<guru::env::DirEntry>, guru::env::EnvError>> {
        self.0.read_dir(path)
    }

    fn create_dir<'a>(
        &'a self,
        path: &'a EnvPath,
    ) -> futures::future::BoxFuture<'a, Result<(), guru::env::EnvError>> {
        self.0.create_dir(path)
    }

    fn rename<'a>(
        &'a self,
        from: &'a EnvPath,
        to: &'a EnvPath,
    ) -> futures::future::BoxFuture<'a, Result<(), guru::env::EnvError>> {
        self.0.rename(from, to)
    }

    fn remove<'a>(
        &'a self,
        path: &'a EnvPath,
        kind: guru::env::RemoveKind,
    ) -> futures::future::BoxFuture<'a, Result<(), guru::env::EnvError>> {
        self.0.remove(path, kind)
    }

    fn write_stream<'a>(
        &'a self,
        path: &'a EnvPath,
        data: guru::env::ByteStream,
        options: &'a guru::env::WriteOptions,
    ) -> futures::future::BoxFuture<'a, Result<guru::env::WriteReport, guru::env::EnvError>> {
        self.0.write_stream(path, data, options)
    }

    fn canonicalize<'a>(
        &'a self,
        path: &'a EnvPath,
    ) -> futures::future::BoxFuture<'a, Result<EnvPath, guru::env::EnvError>> {
        self.0.canonicalize(path)
    }

    fn spawn<'a>(
        &'a self,
        command: &'a CommandSpec,
    ) -> futures::future::BoxFuture<'a, Result<guru::env::Child, guru::env::EnvError>> {
        self.0.spawn(command)
    }

    fn agent_host_facts<'a>(
        &'a self,
        local: &'a guru::core::agent::placement::LocalDirs,
    ) -> futures::future::BoxFuture<
        'a,
        Result<guru::core::agent::placement::HostFacts, guru::env::EnvError>,
    > {
        self.0.agent_host_facts(local)
    }
}

/// Plan agent-protection §5.4: an environment that reports another kind's facts fails the
/// host check instead of having them assessed.
#[tokio::test]
async fn facts_of_another_kind_fail_the_host_check_and_are_logged()
-> Result<(), Box<dyn std::error::Error>> {
    use guru::core::agent::placement::LocalDirs;
    use guru::env::EnvOp;

    let log = Captured::default();
    let _guard = log.install();
    let env = EnvHandle::new(Arc::new(ClaimsContainer(LocalEnv::new())));
    assert!(!env.id().is_local());
    let error = env
        .agent_host_facts(&LocalDirs::default())
        .await
        .err()
        .ok_or("the facts were accepted")?;
    assert_eq!(error.op(), EnvOp::HostCheck);
    log.take_violation("EnvHandle::agent_host_facts");
    Ok(())
}

/// The release binary holds none of the messages that the `contracts` crate gives a failed
/// check (`Pre-condition of {function} violated: ...`): no contract check is compiled in,
/// however the binary is built (design D34, plan M9.5). A debug binary holds them all.
#[test]
fn the_release_binary_holds_no_contract_checks() -> io::Result<()> {
    let binary = std::fs::read(env!("CARGO_BIN_EXE_guru"))?;
    for message in [
        "Pre-condition of ",
        "Post-condition of ",
        "Invariant (as pre-condition) of ",
        "Invariant (as post-condition) of ",
    ] {
        let found = binary
            .windows(message.len())
            .any(|window| window == message.as_bytes());
        assert!(!found, "the release binary holds {message:?}");
    }
    Ok(())
}
