//! The AI agent pane (design §16, plan M8.1–M8.3): agent sessions, the transcript and the
//! prompt, `:Agent`, and the requests of agents that the user decides.
//!
//! Each session is one agent process, started by the ACP service in the project's
//! environment (design D24) with the tab page's working directory as the project root. That
//! environment is a container or an SSH host: `:Agent new` refuses a local working directory
//! before it makes anything (plan agent-protection E1). The
//! pane is a right-hand panel of two windows: the transcript, a read-only Markdown buffer that
//! guru renders from the session's [`Transcript`], and the prompt below it, an ordinary buffer
//! edited with every Vim command. The transcript window's status line is the session's header,
//! and the prompt window's lists the context attached to the next prompt.
//!
//! Agents ask before they act, and guru asks the user: permission requests, commands, and
//! reads and writes that leave the project wait in a queue and are asked one at a time in
//! Normal mode, when no typed key can answer them by accident, with the safe answer first.

use std::collections::HashMap;
use std::sync::Arc;

use crate::core::agent::config::{AgentConfig, ReviewPolicy};
use crate::core::agent::placement::{Acknowledged, AgentHost, Finding, PlacementError};
use crate::core::agent::protocol::{
    AgentCommand, AgentEvent, AgentInfo, AgentRequest, AuthMethod, PermissionKind,
    PermissionOption, Place, PromptBlock, Reply, RequestId, SessionId, SessionUpdate, TerminalSpec,
    ToolCallPatch, ToolKind, select_lines,
};
use crate::core::agent::transcript::{Entry, Speaker, Transcript};
use crate::core::buffer::{BufferId, BufferKind, LoadState};
use crate::core::event::Effect;
use crate::core::keymap::{Key, KeyInput};
use crate::core::layout::Direction;
use crate::core::location::{EnvId, EnvPath, Location};
use crate::core::options::{OptionId, OptionValue};
use crate::core::picker::{PickTarget, PickerItem, PickerSource};
use crate::core::text::{ByteCol, LineIdx, Position, Text, make_visible};

use super::Editor;
use super::buflist::ReturnColumn;
use super::files::{Prompt, PromptChoice, PromptPurpose};
use super::windows::Leave;

/// The subcommands of `:Agent`, in the order completion offers them.
pub(super) const SUBCOMMANDS: [&str; 17] = [
    "toggle", "new", "agents", "send", "cancel", "add", "review", "accept", "reject", "mode",
    "sessions", "show", "stop", "restart", "login", "log", "help",
];

/// The narrowest and widest the pane is, in columns; it takes two fifths of the screen
/// between them.
const PANE_WIDTH: (usize, usize) = (30, 80);

/// The height of the prompt window, in lines.
const PROMPT_HEIGHT: usize = 6;

/// How many lines of an agent's standard error the transcript shows when the agent exits.
const STDERR_LINES: usize = 10;

/// Where a session is in its life.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SessionState {
    /// The agent is starting.
    Starting,
    /// The agent waits for the user to sign in.
    SigningIn,
    /// The session is open.
    Ready,
    /// The agent could not start.
    Failed(String),
    /// The agent's process ended.
    Ended(String),
}

/// What follows a sign-in in the terminal that succeeded (plan more-agents D7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum AfterSignIn {
    /// A terminal method chosen in the sign-in question: the service opens the session
    /// again, as after `authenticate`.
    Open(String),
    /// A `sign_in` command, or `:Agent login`: the agent starts again, so that it reads the
    /// new credentials.
    Restart,
}

/// What is attached to the next prompt (design §16.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Attachment {
    /// A file, or some of its lines (1-based, inclusive).
    File {
        /// The buffer's file.
        location: Location,
        lines: Option<(usize, usize)>,
        /// The file's path where the agent runs: its own, or the container path of a local
        /// file in the container's bind mount; `None` if the agent cannot reach it, and its
        /// text goes with its name (plan agent-protection §5.10).
        reach: Option<EnvPath>,
    },
    /// A buffer's diagnostics, as text: `location` names the file as the agent knows it.
    Diagnostics { location: Location, text: String },
}

impl Attachment {
    /// The attachment as the prompt window and the transcript name it.
    fn label(&self, root: &EnvPath) -> String {
        match self {
            Attachment::File {
                location,
                lines,
                reach,
            } => {
                let name = match reach {
                    Some(path) => relative(root, path),
                    None => location.to_string(),
                };
                match lines {
                    Some((first, last)) => format!("{name}:{first}-{last}"),
                    None => name,
                }
            }
            Attachment::Diagnostics { location, .. } => {
                format!("{} (diagnostics)", relative(root, &location.path))
            }
        }
    }
}

/// A file the agent cannot reach, as prompt text: its name, and its text if guru has it.
fn unreachable_file(
    location: &Location,
    lines: Option<(usize, usize)>,
    text: Option<String>,
) -> String {
    let name = match lines {
        Some((first, last)) => format!("{location}, lines {first}-{last}"),
        None => location.to_string(),
    };
    match text {
        Some(text) => format!("The file {name}, which you cannot open:\n{text}"),
        None => format!("The file {name}, which you cannot open, could not be read."),
    }
}

/// `path` relative to `root`, if it is under it; otherwise whole.
pub(super) fn relative(root: &EnvPath, path: &EnvPath) -> String {
    let root = root.as_bytes();
    let rest = path
        .as_bytes()
        .strip_prefix(root)
        .and_then(|r| r.strip_prefix(b"/").or((root.ends_with(b"/")).then_some(r)));
    match rest {
        Some(rest) if !rest.is_empty() => String::from_utf8_lossy(rest).into_owned(),
        _ => path.to_string(),
    }
}

/// The most findings the question about a container lists; the transcript has them all.
const HOST_QUESTION_FINDINGS: usize = 8;

/// The question about a container's findings (plan agent-protection §4.5): the riskiest
/// first, at most [`HOST_QUESTION_FINDINGS`] and fewer on a short screen, so that the
/// container's name and the choices always fit.
fn host_question_message(host: &AgentHost, findings: &[Finding], height: u16) -> String {
    // The first line, the last two, and the choices take four rows.
    let room = usize::from(height)
        .saturating_sub(4)
        .clamp(1, HOST_QUESTION_FINDINGS);
    // A line saying how many more takes the place of one finding.
    let shown = if findings.len() > room {
        room.saturating_sub(1).max(1)
    } else {
        findings.len()
    };
    let mut message = format!("{host} weakens its isolation from this machine:");
    for finding in findings.iter().take(shown) {
        message.push_str(&format!("\n  - {finding}"));
    }
    let more = findings.len().saturating_sub(shown);
    if more > 0 {
        message.push_str(&format!("\n  … and {more} more (see the agent transcript)"));
    }
    message.push_str("\nAn agent there may reach this machine with your access.");
    message
}

/// Whether a question has no meaning once its session's agent is stopped or started again.
fn moot_when_gone(question: &Question) -> bool {
    matches!(question, Question::SignIn { .. } | Question::Host { .. })
}

/// What an item of the picker of agents says after the command line: the gateway the
/// agent's models come through, and whether its key is missing.
fn agent_gateway_label(agent: &AgentConfig) -> String {
    match &agent.gateway {
        Some(used) if used.key_set => format!(" via {}", used.gateway.title()),
        Some(used) => format!(" via {} (needs api_key)", used.gateway.title()),
        None => String::new(),
    }
}

/// One agent session.
#[derive(Debug)]
pub(super) struct Session {
    pub(super) id: SessionId,
    pub(super) config: Arc<AgentConfig>,
    /// Where the agent runs: never the local machine (plan agent-protection §5.2).
    pub(super) env: AgentHost,
    pub(super) root: EnvPath,
    pub(super) state: SessionState,
    pub(super) info: Option<AgentInfo>,
    pub(super) mode: Option<String>,
    pub(super) transcript: Transcript,
    pub(super) transcript_buffer: BufferId,
    pub(super) prompt_buffer: BufferId,
    /// The turn that runs.
    pub(super) turn: Option<u64>,
    /// The last turn sent.
    pub(super) last_turn: u64,
    /// The user allowed writes for the turn that runs (design §16.5).
    pub(super) turn_writes: bool,
    /// Commands the user allowed in the turn that runs by allowing a tool call that runs one:
    /// each lets one command run without asking again (review M8 C-2).
    pub(super) command_permits: u32,
    /// The user allowed writes, or commands, for the whole session.
    pub(super) session_writes: bool,
    pub(super) session_commands: bool,
    pub(super) attachments: Vec<Attachment>,
    /// The terminals of the session, with the turn each belongs to.
    pub(super) terminals: HashMap<String, u64>,
    /// The turns whose writes can be reviewed.
    pub(super) turns: Vec<super::agent_edit::TurnRecord>,
    /// The ways to sign in the agent offered when it last started, for `:Agent login`.
    pub(super) auth_methods: Vec<AuthMethod>,
}

impl Session {
    /// The turn updates belong to: the one that runs, or else the last.
    fn current_turn(&self) -> u64 {
        self.turn.unwrap_or(self.last_turn)
    }

    fn name(&self) -> &str {
        &self.config.name
    }

    fn reset_turn(&mut self) {
        self.turn = None;
        self.turn_writes = false;
        self.command_permits = 0;
    }
}

/// A question about an agent's request, or an answer the user is asked for.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Question {
    /// `session/request_permission`.
    Permission {
        session: SessionId,
        id: RequestId,
        tool: ToolCallPatch,
        /// The call's kind, from the request or else from the call's notifications.
        kind: ToolKind,
        options: Vec<PermissionOption>,
    },
    /// A read outside the project, or in a protected directory.
    Read {
        session: SessionId,
        id: RequestId,
        path: EnvPath,
        place: Place,
        line: Option<u32>,
        limit: Option<u32>,
    },
    /// A write without permission, outside the project, or in a protected directory.
    Write {
        session: SessionId,
        id: RequestId,
        path: EnvPath,
        place: Place,
        content: String,
    },
    /// A write to a file with unsaved changes of the user's: which version to keep.
    Keep {
        session: SessionId,
        id: RequestId,
        path: EnvPath,
        content: String,
    },
    /// A command to run in a terminal.
    Command {
        session: SessionId,
        id: RequestId,
        spec: TerminalSpec,
    },
    /// The agent needs the user to sign in: with one of its methods, or with its `sign_in`
    /// command, offered last.
    SignIn {
        session: SessionId,
        methods: Vec<AuthMethod>,
        command: Vec<String>,
        sign_in: Option<Vec<String>>,
    },
    /// A turn wrote files: review, accept, or reject them (`review = "always"`).
    TurnEnded { session: SessionId, turn: u64 },
    /// Project buffers have unsaved changes as a prompt is sent (design §16.5).
    CleanStart {
        session: SessionId,
        buffers: Vec<BufferId>,
    },
    /// A file written in a turn being rejected changed after the agent wrote it.
    RestoreChanged {
        session: SessionId,
        turn: u64,
        path: EnvPath,
    },
    /// The container's isolation is weakened: refuse, or start the agent anyway (plan
    /// agent-protection §5.8).
    Host {
        session: SessionId,
        host: AgentHost,
        container_id: String,
        findings: Vec<Finding>,
    },
}

impl Question {
    pub(super) fn session(&self) -> SessionId {
        match self {
            Question::Permission { session, .. }
            | Question::Read { session, .. }
            | Question::Write { session, .. }
            | Question::Keep { session, .. }
            | Question::Command { session, .. }
            | Question::SignIn { session, .. }
            | Question::TurnEnded { session, .. }
            | Question::CleanStart { session, .. }
            | Question::RestoreChanged { session, .. }
            | Question::Host { session, .. } => *session,
        }
    }

    /// The agent's request the question answers, if it answers one.
    pub(super) fn request(&self) -> Option<&RequestId> {
        match self {
            Question::Permission { id, .. }
            | Question::Read { id, .. }
            | Question::Write { id, .. }
            | Question::Keep { id, .. }
            | Question::Command { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The answer the agent gets when the question goes away unanswered.
    fn dropped_reply(&self) -> Option<Reply> {
        match self {
            Question::Permission { .. } => Some(Reply::Permission(None)),
            Question::Read { .. }
            | Question::Write { .. }
            | Question::Keep { .. }
            | Question::Command { .. } => Some(Reply::Error("the turn was cancelled".into())),
            _ => None,
        }
    }
}

/// The agent pane's state.
#[derive(Debug, Default)]
pub(super) struct AgentState {
    pub(super) config: crate::core::agent::config::AgentsConfig,
    pub(super) sessions: Vec<Session>,
    next_session: u64,
    /// The session the pane shows.
    pub(super) shown: Option<SessionId>,
    /// Questions waiting to be asked, the first next.
    pub(super) questions: std::collections::VecDeque<Question>,
    /// The writes, reviews, and restores in progress (see `agent_edit`).
    pub(super) edits: super::agent_edit::EditState,
    /// The id of the container each host was last seen to be (plan agent-protection §5.8).
    host_containers: HashMap<AgentHost, String>,
    /// The findings the user started an agent anyway with, by container id, until guru exits.
    acknowledged: HashMap<String, Vec<Finding>>,
}

impl AgentState {
    pub(super) fn new(config: crate::core::agent::config::AgentsConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    pub(super) fn session(&self, id: SessionId) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    pub(super) fn session_mut(&mut self, id: SessionId) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    /// The user's "Start anyway" for the container `host` was last seen to be, if any: the
    /// host check allows it only for that container's id (plan agent-protection §5.8).
    fn acknowledgement(&self, host: &AgentHost) -> Option<Acknowledged> {
        let container_id = self.host_containers.get(host)?;
        let findings = self.acknowledged.get(container_id)?;
        Some(Acknowledged {
            container_id: container_id.clone(),
            findings: findings.clone(),
        })
    }

    /// The session whose transcript or prompt `buffer` is.
    pub(super) fn session_of_buffer(&self, buffer: BufferId) -> Option<SessionId> {
        self.sessions
            .iter()
            .find(|s| s.transcript_buffer == buffer || s.prompt_buffer == buffer)
            .map(|s| s.id)
    }
}

/// How a state is shown in the header.
fn state_word(session: &Session, asking: bool) -> String {
    match &session.state {
        SessionState::Starting => "starting".into(),
        SessionState::SigningIn => "signing in".into(),
        SessionState::Ready if asking => "● waiting for you".into(),
        SessionState::Ready if session.turn.is_some() => "● working".into(),
        SessionState::Ready => "ready".into(),
        SessionState::Failed(_) => "failed".into(),
        SessionState::Ended(_) => "ended".into(),
    }
}

impl Editor {
    // ---------------------------------------------------------------------------------------
    // Sessions.
    // ---------------------------------------------------------------------------------------

    /// The session `:Agent` commands act on: the one whose pane buffer is current, or else
    /// the one the current tab page's pane shows (plan more-agents D15).
    pub(super) fn agent_target(&self) -> Option<SessionId> {
        self.agents
            .session_of_buffer(self.window.buffer())
            .or(self.tab.agent_shown)
            .filter(|id| self.agents.session(*id).is_some())
    }

    /// Starts a session of agent `name` in the tab page's working directory, and shows it.
    /// There is no default agent (plan more-agents D1): the user names or picks one.
    pub(super) fn agent_new(&mut self, name: &str) {
        let Some(config) = self.agents.config.get(name).cloned() else {
            self.error(format!(
                "guru: no agent named {}; agents: {}",
                make_visible(name),
                self.agent_names()
            ));
            return;
        };
        // An agent whose gateway has no key could only fail (plan more-agents §5.4).
        if let Some(used) = config.gateway.as_ref().filter(|g| !g.key_set) {
            self.error(format!(
                "guru: agent {} needs api_key in [gateways.{}]",
                make_visible(name),
                used.gateway
            ));
            return;
        }
        // Agents never run in the local environment (plan agent-protection E1): refused
        // before anything is made.
        let Some((root, host)) = self.agent_root() else {
            return;
        };
        self.agents.next_session += 1;
        let id = SessionId(self.agents.next_session);
        let transcript_buffer = self.new_transcript_buffer();
        let prompt_buffer = self.new_prompt_buffer();
        let mut transcript = Transcript::new();
        transcript.push(Entry::Note {
            turn: 0,
            text: format!(
                "starting {} ({}) in {}",
                config.name,
                config.command_line(),
                root
            ),
        });
        self.agents.sessions.push(Session {
            id,
            config: Arc::clone(&config),
            env: host.clone(),
            root: root.path.clone(),
            state: SessionState::Starting,
            info: None,
            mode: None,
            transcript,
            transcript_buffer,
            prompt_buffer,
            turn: None,
            last_turn: 0,
            turn_writes: false,
            command_permits: 0,
            session_writes: false,
            session_commands: false,
            attachments: Vec::new(),
            terminals: HashMap::new(),
            turns: Vec::new(),
            auth_methods: Vec::new(),
        });
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::Start {
                session: id,
                start: Box::new(crate::core::agent::protocol::StartRequest {
                    acknowledged: self.agents.acknowledgement(&host),
                    config,
                    env: host,
                    root: root.path,
                    resume: None,
                }),
            })));
        self.agent_show(id, true);
    }

    /// The agents' names, for messages: the presets, then the agents the configuration adds.
    fn agent_names(&self) -> String {
        self.agents
            .config
            .names()
            .iter()
            .map(|n| make_visible(n).into_owned())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The tab page's working directory, if an agent may run there; otherwise says why not
    /// (plan agent-protection E1).
    fn agent_root(&mut self) -> Option<(Location, AgentHost)> {
        let Some(root) = self.current_dir().cloned() else {
            self.error("guru: the working directory is not known");
            return None;
        };
        match AgentHost::try_from(root.env.clone()) {
            Ok(host) => Some((root, host)),
            Err(_) => {
                let message = self.local_agent_message(&root);
                self.error(message);
                None
            }
        }
    }

    /// Opens the picker of agents (`:Agent agents`, `agent.new`): picking one starts it
    /// (plan more-agents D2). A local working directory is refused first, so that the
    /// picker is never a step towards a refusal.
    fn agent_pick(&mut self) {
        if self.agent_root().is_none() {
            return;
        }
        let agents: Vec<Arc<AgentConfig>> = self
            .agents
            .config
            .names()
            .iter()
            .filter_map(|n| self.agents.config.get(n).cloned())
            .collect();
        let names: Vec<String> = agents
            .iter()
            .map(|a| make_visible(&a.name).into_owned())
            .collect();
        let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
        let items: Vec<PickerItem> = agents
            .iter()
            .zip(names)
            .map(|(agent, name)| {
                let pad = width.saturating_sub(name.chars().count());
                let mut text = format!(
                    "{name}{}  {}",
                    " ".repeat(pad),
                    make_visible(&agent.command_line())
                );
                text.push_str(&agent_gateway_label(agent));
                PickerItem {
                    text,
                    target: PickTarget::Agent(agent.name.clone()),
                }
            })
            .collect();
        self.open_items_picker(PickerSource::Agents, items);
    }

    /// Why an agent cannot start in the local working directory `cwd`, and what to do: when
    /// the current buffer is a remote file, how to move the tab page's working directory to
    /// it, since the working directory decides where agents run (design D24).
    fn local_agent_message(&self, cwd: &Location) -> String {
        let remote_dir = self
            .current_buffer()
            .and_then(|b| b.location())
            .filter(|l| !l.env.is_local())
            .and_then(|l| Some(Location::new(l.env.clone(), l.path.parent()?)));
        match remote_dir {
            Some(dir) => format!(
                "guru: the working directory is local ({}); :tcd {} runs agents in {}",
                make_visible(&cwd.to_string()),
                make_visible(&dir.to_string()),
                dir.env
            ),
            None => format!(
                "guru: {}: open the project with :Container up or :Remote ssh",
                PlacementError::Local
            ),
        }
    }

    /// Makes a buffer for a transcript: read-only Markdown, filled by `collect_agent`.
    fn new_transcript_buffer(&mut self) -> BufferId {
        let buffer = self.add_buffer(None, None);
        if let Some(buf) = self.buffers.get_mut(buffer) {
            buf.set_listing(BufferKind::AgentTranscript, "Agent", Text::new());
            let _ = buf
                .options_mut()
                .set(OptionId::ReadOnly, OptionValue::Bool(true));
            let _ = buf
                .options_mut()
                .set(OptionId::FileType, OptionValue::String("markdown".into()));
        }
        self.filetype_changed(buffer);
        buffer
    }

    /// Makes a buffer for a prompt.
    fn new_prompt_buffer(&mut self) -> BufferId {
        let buffer = self.add_buffer(None, None);
        if let Some(buf) = self.buffers.get_mut(buffer) {
            buf.set_agent_prompt("Prompt");
            let _ = buf
                .options_mut()
                .set(OptionId::FileType, OptionValue::String("markdown".into()));
        }
        self.filetype_changed(buffer);
        buffer
    }

    /// Makes the buffers of a session again that `:bwipeout` took away (review M8 H-1): its
    /// transcript is rendered into the new one whole.
    fn ensure_agent_buffers(&mut self, id: SessionId) {
        let Some((transcript, prompt)) = self
            .agents
            .session(id)
            .map(|s| (s.transcript_buffer, s.prompt_buffer))
        else {
            return;
        };
        let mut made = false;
        if !self.buffers.contains_key(transcript) {
            let buffer = self.new_transcript_buffer();
            if let Some(session) = self.agents.session_mut(id) {
                session.transcript_buffer = buffer;
                session.transcript.invalidate();
            }
            made = true;
        }
        if !self.buffers.contains_key(prompt) {
            let buffer = self.new_prompt_buffer();
            if let Some(session) = self.agents.session_mut(id) {
                session.prompt_buffer = buffer;
            }
            made = true;
        }
        if made {
            self.agent_header(id);
        }
    }

    /// A buffer was unloaded (`:bdelete`, `:bunload`): a transcript's text went with it, and
    /// is rendered again whole (review M8 H-1).
    pub(super) fn agent_buffer_unloaded(&mut self, buffer: BufferId) {
        for session in &mut self.agents.sessions {
            if session.transcript_buffer == buffer {
                session.transcript.invalidate();
            }
        }
    }

    /// Starts the agent of an ended session again, continuing its conversation if the agent
    /// can (`:Agent restart`).
    fn agent_restart(&mut self, id: SessionId) {
        let Some(session) = self.agents.session_mut(id) else {
            return;
        };
        if matches!(
            session.state,
            SessionState::Starting | SessionState::Ready | SessionState::SigningIn
        ) {
            self.effects
                .push(Effect::Agent(Box::new(AgentCommand::Stop { session: id })));
        }
        let resume = session.info.as_ref().map(|i| i.session_id.clone());
        session.state = SessionState::Starting;
        session.reset_turn();
        session.transcript.push(Entry::Note {
            turn: session.last_turn,
            text: format!("restarting {}", session.config.name),
        });
        let host = session.env.clone();
        let config = Arc::clone(&session.config);
        let root = session.root.clone();
        let start = crate::core::agent::protocol::StartRequest {
            acknowledged: self.agents.acknowledgement(&host),
            config,
            env: host,
            root,
            resume,
        };
        self.drop_agent_questions(id);
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::Start {
                session: id,
                start: Box::new(start),
            })));
        self.agent_header(id);
    }

    /// Answers the questions of a session's that wait, as the agent's requests go away, and
    /// closes the one asked.
    fn drop_agent_questions(&mut self, id: SessionId) {
        let mut kept = std::collections::VecDeque::new();
        let questions = std::mem::take(&mut self.agents.questions);
        for question in questions {
            if question.session() == id && question.request().is_some() {
                self.reply_dropped(&question);
            } else if question.session() == id && moot_when_gone(&question) {
                // Signing in, or starting despite the findings, is moot once the agent is
                // stopped or started again.
            } else {
                kept.push_back(question);
            }
        }
        self.agents.questions = kept;
        let asked = matches!(
            &self.prompt,
            Some((_, PromptPurpose::Agent(q)))
                if q.session() == id && (q.request().is_some() || moot_when_gone(q))
        );
        if asked && let Some((_, PromptPurpose::Agent(question))) = self.prompt.take() {
            self.reply_dropped(&question);
            self.redraw = true;
        }
    }

    /// Records the findings of a container whose isolation is weakened, and asks whether to
    /// start the agent anyway (plan agent-protection §5.8).
    fn agent_host_question(
        &mut self,
        id: SessionId,
        host: AgentHost,
        container_id: String,
        findings: Vec<Finding>,
    ) {
        if !self
            .agents
            .session(id)
            .is_some_and(|s| s.state == SessionState::Starting)
        {
            return;
        }
        self.agent_note(
            id,
            format!("{host} weakens its isolation from this machine:"),
        );
        for finding in &findings {
            self.agent_note(id, format!("  - {finding}"));
        }
        self.agents
            .host_containers
            .insert(host.clone(), container_id.clone());
        self.agents.questions.push_back(Question::Host {
            session: id,
            host,
            container_id,
            findings,
        });
    }

    /// The user answered the question about a container's findings: refused, the session
    /// fails; started anyway, the answer is kept for the container's id and the agent starts.
    fn agent_host_answered(
        &mut self,
        id: SessionId,
        host: AgentHost,
        container_id: String,
        findings: Vec<Finding>,
        start: bool,
    ) {
        let Some(session) = self
            .agents
            .session(id)
            .filter(|s| s.state == SessionState::Starting)
        else {
            return;
        };
        if !start {
            let error = PlacementError::Refused { host, findings };
            let text = error.to_string();
            if let Some(session) = self.agents.session_mut(id) {
                session.state = SessionState::Failed(text.clone());
                session.reset_turn();
            }
            self.agent_note(id, text.clone());
            let name = self.agent_name(id);
            self.error(format!("guru: agent {name}: {text}"));
            return;
        }
        let resume = session.info.as_ref().map(|i| i.session_id.clone());
        let start = crate::core::agent::protocol::StartRequest {
            config: Arc::clone(&session.config),
            env: host,
            root: session.root.clone(),
            resume,
            acknowledged: Some(Acknowledged {
                container_id: container_id.clone(),
                findings: findings.clone(),
            }),
        };
        self.agents.acknowledged.insert(container_id, findings);
        self.agent_note(id, "starting anyway");
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::Start {
                session: id,
                start: Box::new(start),
            })));
    }

    fn reply_dropped(&mut self, question: &Question) {
        if let (Some(id), Some(reply)) = (question.request(), question.dropped_reply()) {
            self.agent_reply(question.session(), id.clone(), reply);
        }
    }

    pub(super) fn agent_reply(&mut self, session: SessionId, id: RequestId, reply: Reply) {
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::Reply {
                session,
                id,
                reply,
            })));
    }

    /// Adds a note of guru's to a session's transcript.
    pub(super) fn agent_note(&mut self, id: SessionId, text: impl Into<String>) {
        if let Some(session) = self.agents.session_mut(id) {
            let turn = session.current_turn();
            session.transcript.push(Entry::Note {
                turn,
                text: text.into(),
            });
        }
    }

    // ---------------------------------------------------------------------------------------
    // News from the ACP service.
    // ---------------------------------------------------------------------------------------

    /// Takes news from the ACP service.
    pub(super) fn agent_event(&mut self, event: AgentEvent) {
        let id = event.session();
        if self.agents.session(id).is_none() {
            return;
        }
        match event {
            AgentEvent::Started { info, .. } => {
                if let Some(session) = self.agents.session_mut(id) {
                    session.state = SessionState::Ready;
                    session.mode.clone_from(&info.current_mode);
                    session.auth_methods.clone_from(&info.auth_methods);
                    let mut text = format!(
                        "{} is ready",
                        info.name
                            .clone()
                            .unwrap_or_else(|| session.config.name.clone())
                    );
                    if info.resumed {
                        text.push_str("; the earlier conversation continues");
                    }
                    if !info.modes.is_empty() {
                        let modes: Vec<&str> = info.modes.iter().map(|m| m.id.as_str()).collect();
                        text.push_str(&format!("; modes: {}", modes.join(", ")));
                    }
                    session.info = Some(*info);
                    session.transcript.push(Entry::Note { turn: 0, text });
                }
            }
            AgentEvent::StartFailed { error, details, .. } => {
                if let Some(session) = self.agents.session_mut(id) {
                    session.state = SessionState::Failed(error.clone());
                    session.reset_turn();
                }
                self.agent_note(id, format!("could not start: {error}"));
                for line in details {
                    self.agent_note(id, line);
                }
                let name = self.agent_name(id);
                self.error(format!("guru: agent {name}: {error}"));
            }
            AgentEvent::HostQuestion {
                host,
                container_id,
                findings,
                ..
            } => self.agent_host_question(id, host, container_id, findings),
            AgentEvent::AuthRequired {
                methods, command, ..
            } => {
                let mut sign_in = None;
                if let Some(session) = self.agents.session_mut(id) {
                    session.state = SessionState::SigningIn;
                    session.auth_methods.clone_from(&methods);
                    sign_in.clone_from(&session.config.sign_in);
                }
                self.agent_note(id, "the agent needs you to sign in");
                self.agents.questions.push_back(Question::SignIn {
                    session: id,
                    methods,
                    command,
                    sign_in,
                });
            }
            AgentEvent::Update { update, .. } => self.agent_update(id, *update),
            AgentEvent::Request {
                id: rid, request, ..
            } => self.agent_request(id, rid, *request),
            AgentEvent::RequestGone { id: rid, .. } => {
                self.agents
                    .questions
                    .retain(|q| !(q.session() == id && q.request() == Some(&rid)));
                let asked = matches!(
                    &self.prompt,
                    Some((_, PromptPurpose::Agent(q))) if q.session() == id && q.request() == Some(&rid)
                );
                if asked {
                    self.prompt = None;
                    self.redraw = true;
                }
                self.agent_request_gone(id, &rid);
            }
            AgentEvent::TurnEnded { turn, result, .. } => self.agent_turn_ended(id, turn, result),
            AgentEvent::Notice { text, .. } => {
                self.agent_note(id, text.clone());
                let name = self.agent_name(id);
                self.info(format!("agent {name}: {text}"));
            }
            AgentEvent::ModeSet { mode, .. } => {
                if let Some(session) = self.agents.session_mut(id) {
                    session.mode = Some(mode.clone());
                }
                self.agent_note(id, format!("mode: {mode}"));
            }
            AgentEvent::TerminalStarted {
                terminal, command, ..
            } => {
                if let Some(session) = self.agents.session_mut(id) {
                    let turn = session.current_turn();
                    session.terminals.insert(terminal.clone(), turn);
                    session.transcript.add_terminal(turn, &terminal, &command);
                }
            }
            AgentEvent::TerminalOutput { terminal, text, .. } => {
                if let Some(session) = self.agents.session_mut(id) {
                    let limit = session.config.output_limit;
                    session
                        .transcript
                        .add_terminal_output(&terminal, &text, limit);
                }
            }
            AgentEvent::TerminalExited {
                terminal,
                status,
                truncated,
                ..
            } => {
                if let Some(session) = self.agents.session_mut(id) {
                    let status = if truncated {
                        format!("{status} (only the end of the output is kept)")
                    } else {
                        status
                    };
                    session.transcript.end_terminal(&terminal, &status);
                }
                // The command may have changed files (design §16.3).
                self.agent_checktime(id);
            }
            AgentEvent::Exited { status, stderr, .. } => {
                let mut turn_ended = false;
                if let Some(session) = self.agents.session_mut(id) {
                    turn_ended = session.turn.is_some();
                    if !matches!(session.state, SessionState::Failed(_)) {
                        session.state = SessionState::Ended(status.clone());
                    }
                    session.reset_turn();
                    session.terminals.clear();
                }
                let tail: Vec<&str> = stderr.lines().collect();
                let tail = tail
                    .get(tail.len().saturating_sub(STDERR_LINES)..)
                    .unwrap_or_default()
                    .join(" | ");
                let mut text = format!("the agent {status}");
                if !tail.is_empty() {
                    text.push_str(&format!("; its last output: {tail}"));
                }
                text.push_str("; :Agent restart starts it again");
                self.agent_note(id, text);
                self.drop_agent_questions(id);
                self.agent_edits_dropped(id);
                if turn_ended {
                    self.agent_checktime(id);
                }
            }
            AgentEvent::Log { text, .. } => {
                let name = self.agent_name(id);
                let mut lines = vec![format!("agent {name} (session {id}):")];
                if text.is_empty() {
                    lines.push("(no output)".to_string());
                } else {
                    lines.extend(text.lines().map(str::to_string));
                }
                self.show_output(lines);
            }
        }
        self.agent_header(id);
        self.redraw = true;
    }

    fn agent_name(&self, id: SessionId) -> String {
        self.agents
            .session(id)
            .map(|s| s.name().to_string())
            .unwrap_or_default()
    }

    fn agent_update(&mut self, id: SessionId, update: SessionUpdate) {
        let Some(session) = self.agents.session_mut(id) else {
            return;
        };
        let turn = session.current_turn();
        let transcript = &mut session.transcript;
        match update {
            SessionUpdate::UserText(text) => transcript.add_text(turn, Speaker::User, &text),
            SessionUpdate::AgentText(text) => transcript.add_text(turn, Speaker::Agent, &text),
            SessionUpdate::Thought(text) => transcript.add_text(turn, Speaker::Thought, &text),
            SessionUpdate::ToolCall(call) => transcript.add_tool(turn, call),
            SessionUpdate::ToolCallUpdate(patch) => transcript.patch_tool(turn, patch),
            SessionUpdate::Plan(entries) => transcript.set_plan(turn, entries),
            SessionUpdate::Mode(mode) => session.mode = Some(mode),
            SessionUpdate::Commands(_) => {}
        }
    }

    fn agent_turn_ended(
        &mut self,
        id: SessionId,
        turn: u64,
        result: Result<crate::core::agent::protocol::StopReason, String>,
    ) {
        let Some(session) = self.agents.session_mut(id) else {
            return;
        };
        if session.turn == Some(turn) {
            session.reset_turn();
        }
        let text = match &result {
            Ok(reason) => format!("turn {turn}: {reason}"),
            Err(error) => format!("turn {turn} failed: {error}"),
        };
        session.transcript.push(Entry::Note { turn, text });
        let review = session.config.review;
        let wrote = session.turns.iter().any(|t| t.turn == turn && t.is_open());
        // Questions about the turn's requests are moot now.
        self.drop_agent_questions(id);
        if let Err(error) = &result {
            let name = self.agent_name(id);
            self.error(format!("guru: agent {name}: {error}"));
        } else if !self.agent_in_view(id) {
            // Out of sight, an answer would go unnoticed (plan more-agents D18).
            let name = self.agent_name(id);
            self.info(format!(
                "{name} #{id} finished turn {turn}: :Agent show {id}"
            ));
        }
        if wrote {
            match review {
                ReviewPolicy::Always => self
                    .agents
                    .questions
                    .push_back(Question::TurnEnded { session: id, turn }),
                ReviewPolicy::OnDemand => {
                    self.agent_note(id, format!("turn {turn} changed files; gr reviews them"));
                }
            }
        }
    }

    /// Whether a window of the current tab page shows session `id`'s transcript.
    fn agent_in_view(&self, id: SessionId) -> bool {
        let Some(transcript) = self.agents.session(id).map(|s| s.transcript_buffer) else {
            return false;
        };
        self.window_ids().into_iter().any(|w| {
            self.window_by_id(w)
                .is_some_and(|w| w.buffer() == transcript)
        })
    }

    /// Checks the loaded buffers of a session's environment for changes a command made
    /// (`:checktime`, design §16.3), and the buffers on this machine of files in its
    /// container's bind mounts (review agent-protection M-1).
    fn agent_checktime(&mut self, id: SessionId) {
        let Some(env) = self.agents.session(id).map(|s| s.env.as_env_id().clone()) else {
            return;
        };
        let info = self.env_info(&env);
        let reached = |location: &Location| {
            location.env == env
                || (location.env.is_local()
                    && info.is_some_and(|info| info.container_path(&location.path).is_some()))
        };
        let checks: Vec<Effect> = self
            .buffers
            .iter()
            .filter(|&(buffer, buf)| {
                buf.load_state() == LoadState::Loaded
                    && !self.is_writing(buffer)
                    && !self.reloading.contains(&buffer)
            })
            .filter_map(|(buffer, buf)| {
                let location = buf.location().filter(|l| reached(l))?;
                Some(Effect::CheckFile {
                    buffer,
                    location: location.clone(),
                    expected: buf.seen_fingerprint()?,
                })
            })
            .collect();
        self.effects.extend(checks);
    }

    // ---------------------------------------------------------------------------------------
    // Requests.
    // ---------------------------------------------------------------------------------------

    fn agent_request(&mut self, id: SessionId, rid: RequestId, request: AgentRequest) {
        let Some(session) = self.agents.session(id) else {
            return;
        };
        let running = session.turn.is_some();
        // An agent acts only in a turn the user started (review M8 M-3): outside one, nothing
        // could cancel its questions, and nobody asked it to read anything.
        if !running {
            self.agent_reply(id, rid, Reply::Error("no turn is running".into()));
            return;
        }
        match request {
            AgentRequest::Permission { tool_call, options } => {
                let mut kind = tool_call.kind.unwrap_or_default();
                if let Some(session) = self.agents.session_mut(id) {
                    let turn = session.current_turn();
                    session.transcript.patch_tool(turn, tool_call.clone());
                    session
                        .transcript
                        .set_tool_note(&tool_call.id, Some("awaiting permission".into()));
                    // A patch may leave out the kind its call was announced with (review M8
                    // C-2).
                    kind = session.transcript.tool_kind(&tool_call.id).unwrap_or(kind);
                }
                self.agents.questions.push_back(Question::Permission {
                    session: id,
                    id: rid,
                    tool: tool_call,
                    kind,
                    options,
                });
            }
            AgentRequest::ReadFile {
                path,
                place,
                line,
                limit,
            } => {
                if place == Place::Inside {
                    self.agent_serve_read(id, rid, &path, line, limit);
                } else {
                    self.agents.questions.push_back(Question::Read {
                        session: id,
                        id: rid,
                        path,
                        place,
                        line,
                        limit,
                    });
                }
            }
            AgentRequest::WriteFile {
                path,
                place,
                content,
            } => {
                let allowed =
                    session.turn_writes || session.session_writes || session.config.allow_writes;
                if place == Place::Inside && allowed {
                    self.agent_write(id, rid, path, content);
                } else {
                    self.agents.questions.push_back(Question::Write {
                        session: id,
                        id: rid,
                        path,
                        place,
                        content,
                    });
                }
            }
            AgentRequest::CreateTerminal {
                command,
                args,
                env,
                cwd,
                output_limit,
            } => {
                let limit = output_limit
                    .and_then(|l| usize::try_from(l).ok())
                    .map_or(session.config.output_limit, |l| {
                        l.min(session.config.output_limit)
                    });
                let spec = TerminalSpec {
                    command,
                    args,
                    env,
                    cwd: cwd.unwrap_or_else(|| session.root.clone()),
                    output_limit: limit.max(1),
                };
                let allowed = !session.config.confirm_commands || session.session_commands;
                let permitted = !allowed && session.command_permits > 0;
                if permitted && let Some(session) = self.agents.session_mut(id) {
                    // The tool call the user allowed runs its command.
                    session.command_permits -= 1;
                    let note = format!(
                        "running {} under the permission you gave",
                        spec.command_line()
                    );
                    self.agent_note(id, note);
                }
                if allowed || permitted {
                    self.agent_run(id, rid, spec);
                } else {
                    self.agents.questions.push_back(Question::Command {
                        session: id,
                        id: rid,
                        spec,
                    });
                }
            }
        }
    }

    /// Serves `fs/read_text_file`: a buffer's text, unsaved changes included, if a buffer
    /// holds the file; otherwise the ACP service reads it.
    fn agent_serve_read(
        &mut self,
        id: SessionId,
        rid: RequestId,
        path: &EnvPath,
        line: Option<u32>,
        limit: Option<u32>,
    ) {
        let Some(env) = self.agents.session(id).map(|s| s.env.as_env_id().clone()) else {
            return;
        };
        let location = Location::new(env, path.clone());
        // A file in a container's bind mount may be open under its local name only (plan
        // agent-protection §5.10).
        let content = self.buffer_content(&location).or_else(|| {
            self.agent_local_name(&location)
                .and_then(|local| self.buffer_content(&local))
        });
        if let Some(content) = content {
            let text = select_lines(&content, line, limit);
            self.agent_reply(id, rid, Reply::Content(text));
        } else {
            self.effects
                .push(Effect::Agent(Box::new(AgentCommand::ReadFile {
                    session: id,
                    id: rid,
                    path: path.clone(),
                    line,
                    limit,
                })));
        }
    }

    /// The text of the loaded or new buffer that holds `location`, as its file would be
    /// written: with a final line break where the buffer writes one.
    pub(super) fn buffer_content(&self, location: &Location) -> Option<String> {
        let (buffer, buf) = self
            .buffers
            .iter()
            .find(|(_, b)| b.location() == Some(location))?;
        if !matches!(buf.load_state(), LoadState::Loaded | LoadState::New) {
            return None;
        }
        let mut content = buf.text().contents();
        // The format decides also for empty text: a file that is one line break reads as no
        // text and writes as a line break (review M8 H-4).
        let final_newline = self
            .save_format(buffer, None)
            .is_some_and(|f| f.final_newline);
        if final_newline {
            content.push('\n');
        }
        Some(content)
    }

    /// Runs a command the user allowed (or that needs no confirmation).
    fn agent_run(&mut self, id: SessionId, rid: RequestId, spec: TerminalSpec) {
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::RunTerminal {
                session: id,
                id: rid,
                terminal: Box::new(spec),
            })));
    }

    // ---------------------------------------------------------------------------------------
    // Questions.
    // ---------------------------------------------------------------------------------------

    /// Whether agent questions wait to be asked.
    pub(super) fn agent_questions_waiting(&self) -> bool {
        !self.agents.questions.is_empty()
    }

    /// Asks the next agent question, when no typed key can answer it by accident.
    pub(super) fn next_agent_question(&mut self) {
        if self.agents.questions.is_empty() || self.input.is_some() || !self.ready_for_check() {
            return;
        }
        let Some(question) = self.agents.questions.pop_front() else {
            return;
        };
        let Some(prompt) = self.agent_prompt_for(&question) else {
            return;
        };
        let id = question.session();
        self.ask(prompt, PromptPurpose::Agent(Box::new(question)));
        self.agent_header(id);
    }

    /// The prompt that asks `question`.
    fn agent_prompt_for(&self, question: &Question) -> Option<Prompt> {
        let session = self.agents.session(question.session())?;
        let who = format!("Agent {} (session {})", session.name(), session.id);
        let choice = |label: &str| PromptChoice {
            label: label.to_string(),
            key: label
                .chars()
                .next()
                .and_then(|c| c.to_lowercase().next())
                .unwrap_or(' '),
        };
        let (message, choices) = match question {
            Question::Permission {
                tool,
                kind,
                options,
                ..
            } => {
                let title = tool.title.clone().unwrap_or_else(|| "a tool call".into());
                let mut message = format!("{who} asks permission: {title} ({kind:?})");
                if let Some(locations) = tool.locations.as_ref().filter(|l| !l.is_empty()) {
                    message.push_str(&format!("\nFiles: {}", locations.join(", ")));
                }
                // Each of the agent's answers has a key of its own, so that the user sees
                // which one a key picks (review M8 M-2).
                let mut choices = vec![choice("Reject")];
                for (i, option) in options.iter().take(9).enumerate() {
                    let key =
                        char::from_digit(u32::try_from(i + 1).unwrap_or(9), 10).unwrap_or('9');
                    let how = match option.kind {
                        PermissionKind::AllowOnce => "allows this call",
                        PermissionKind::AllowAlways => "allows such calls from now on",
                        PermissionKind::RejectOnce => "rejects this call",
                        PermissionKind::RejectAlways => "rejects such calls from now on",
                    };
                    message.push_str(&format!("\n{key}: {} ({how})", option.name));
                    choices.push(PromptChoice {
                        label: format!("{key} {}", option.name),
                        key,
                    });
                }
                if kind.writes() {
                    message.push_str(
                        "\nAllowing it also allows the agent's writes in the project for the \
                         turn; allowing such calls, for the session.",
                    );
                } else if kind.runs() {
                    message.push_str(
                        "\nAllowing it lets the agent run one command without asking again.",
                    );
                }
                (message, choices)
            }
            Question::Read { path, place, .. } => {
                let mut message = format!("{who} wants to read {path}");
                message.push_str(&place_risk(place, &session.root));
                (message, vec![choice("Refuse"), choice("Allow once")])
            }
            Question::Write {
                path,
                place,
                content,
                ..
            } => {
                let mut message = format!("{who} wants to write {path}");
                let location = Location::new(session.env.as_env_id().clone(), path.clone());
                let lines = content.lines().count();
                match self.buffer_content(&location) {
                    Some(old) => {
                        let (added, removed) = super::agent_edit::line_change(&old, content);
                        message.push_str(&format!(" (+{added} -{removed} lines)"));
                    }
                    None => message.push_str(&format!(" ({lines} lines)")),
                }
                message.push_str(&place_risk(place, &session.root));
                let mut choices = vec![choice("Refuse"), choice("Allow once")];
                if *place == Place::Inside {
                    message.push_str("\nSession allows its writes in the project for the session.");
                    choices.push(choice("Session"));
                }
                (message, choices)
            }
            Question::Keep { path, .. } => {
                // The changes may be in the file's buffer on this machine only (plan
                // agent-protection §5.10), which keeps them in its history. They are the
                // user's, or another session's (plan more-agents D17).
                let asking = question.session();
                let location = Location::new(session.env.as_env_id().clone(), path.clone());
                let in_buffer = self.agent_changed_buffer(&location, asking);
                let mirror = self.agent_changed_mirror(&location, asking);
                let local = mirror
                    .and_then(|(b, _)| self.buffers.get(b))
                    .and_then(|b| b.location())
                    .map(|l| make_visible(&l.to_string()).into_owned());
                let owner = self.agent_keep_owner(&location, asking);
                let whose = match owner.and_then(|o| self.agents.session(o)) {
                    Some(other) => format!("{} #{}'s", other.name(), other.id),
                    None => "yours".to_string(),
                };
                let (keep, back) = if owner.is_some() {
                    ("Keep them", "them")
                } else {
                    ("Keep yours", "yours")
                };
                let path = make_visible(&path.to_string()).into_owned();
                // Taking the agent's is one undo step in each buffer (review agent-protection
                // L-2).
                let message = match (in_buffer.is_some(), local) {
                    (false, Some(local)) => format!(
                        "{who} wrote {path}, which is open on this machine as {local}, with \
                         unsaved changes of {whose}.\n{keep} (the agent's write fails), or take \
                         the agent's (u in that buffer brings {back} back)?"
                    ),
                    (true, Some(local)) => format!(
                        "{who} wrote {path}, which has unsaved changes of {whose} in its buffer \
                         and in {local} on this machine.\n{keep} (the agent's write fails), or \
                         take the agent's (u in each buffer brings {back} back)?"
                    ),
                    (_, None) => format!(
                        "{who} wrote {path}, which has unsaved changes of {whose}.\n{keep} (the \
                         agent's write fails), or take the agent's (u brings {back} back)?"
                    ),
                };
                let first = if owner.is_some() { "Theirs" } else { "Yours" };
                (message, vec![choice(first), choice("Agent's")])
            }
            Question::Command { spec, .. } => {
                let message = format!(
                    "{who} wants to run: {}\nin {}\nSession allows its commands for the session.",
                    spec.command_line(),
                    spec.cwd
                );
                (
                    message,
                    vec![choice("Refuse"), choice("Allow once"), choice("Session")],
                )
            }
            Question::SignIn {
                methods, sign_in, ..
            } => {
                let mut message = format!("{who} needs you to sign in. How?");
                let mut choices = vec![choice("Later")];
                // The agent's methods, then its `sign_in` command (plan more-agents §5.3).
                let shown = methods.len().min(if sign_in.is_some() { 8 } else { 9 });
                let sign_in_line = sign_in.as_ref().map(|words| words.join(" "));
                let entries = methods
                    .iter()
                    .take(shown)
                    .map(|m| {
                        let kind = if m.terminal_args.is_some() {
                            " (in the terminal)"
                        } else {
                            ""
                        };
                        (m.name.clone(), kind, m.description.clone())
                    })
                    .chain(sign_in_line.map(|line| (line, " (in the terminal)", None::<String>)));
                for (i, (name, kind, description)) in entries.enumerate() {
                    let key =
                        char::from_digit(u32::try_from(i + 1).unwrap_or(9), 10).unwrap_or('9');
                    message.push_str(&format!("\n{key}: {}{kind}", make_visible(&name)));
                    // The agent's text: a line break in it would start a line of its own
                    // that looks like another choice (review more-agents M-2).
                    if let Some(description) = &description {
                        message.push_str(&format!(" — {}", make_visible(description)));
                    }
                    choices.push(PromptChoice {
                        label: format!("{key} {}", make_visible(&name)),
                        key,
                    });
                }
                (message, choices)
            }
            Question::TurnEnded { turn, .. } => {
                let files = session
                    .turns
                    .iter()
                    .find(|t| t.turn == *turn)
                    .map_or(0, |t| t.files.len());
                (
                    format!("{who} changed {files} file(s) in turn {turn}."),
                    vec![
                        choice("Later"),
                        choice("View changes"),
                        choice("Accept"),
                        choice("Reject"),
                    ],
                )
            }
            Question::CleanStart { buffers, .. } => {
                let names: Vec<String> = buffers
                    .iter()
                    .filter_map(|b| self.buffers.get(*b))
                    .map(|b| b.display_name())
                    .collect();
                (
                    format!(
                        "These buffers have unsaved changes, which the agent's edits would \
                         mix with: {}",
                        names.join(", ")
                    ),
                    vec![
                        choice("Cancel"),
                        choice("Save and send"),
                        choice("Ignore and send"),
                    ],
                )
            }
            Question::RestoreChanged { path, turn, .. } => {
                // Another session that wrote the file since, if one did (plan more-agents
                // §5.5).
                let later = session
                    .turns
                    .iter()
                    .find(|t| t.turn == *turn)
                    .and_then(|t| t.files.iter().find(|f| f.location.path == *path))
                    .and_then(|f| f.later.last())
                    .and_then(|(other, _)| self.agents.session(*other))
                    .map(|other| format!("; {} #{} wrote it since", other.name(), other.id))
                    .unwrap_or_default();
                let path = make_visible(&path.to_string()).into_owned();
                (
                    format!(
                        "{path} changed after the agent wrote it in turn {turn}{later}.\nRestore \
                         the version from before the turn anyway?"
                    ),
                    vec![choice("Keep it"), choice("Restore")],
                )
            }
            Question::Host { host, findings, .. } => (
                host_question_message(host, findings, self.screen_size().1),
                vec![choice("Refuse"), choice("Start anyway")],
            ),
        };
        Some(Prompt { message, choices })
    }

    /// The user answered an agent question with choice `picked` (0 is the first, safe one).
    pub(super) fn agent_answered(&mut self, question: Question, picked: usize) {
        let id = question.session();
        match question {
            Question::Permission {
                session,
                id: rid,
                tool,
                kind,
                options,
            } => {
                // Reject picks the agent's answer that rejects this call, or else the one that
                // rejects such calls: ACP keeps "cancelled" for a cancelled turn (review M8
                // M-2).
                let option = match picked.checked_sub(1) {
                    Some(i) => options.get(i),
                    None => options
                        .iter()
                        .find(|o| o.kind == PermissionKind::RejectOnce)
                        .or_else(|| {
                            options
                                .iter()
                                .find(|o| o.kind == PermissionKind::RejectAlways)
                        }),
                };
                let allowed = option.is_some_and(|o| o.kind.allows());
                if let Some(s) = self.agents.session_mut(session) {
                    if allowed {
                        let always = option.is_some_and(|o| o.kind == PermissionKind::AllowAlways);
                        if kind.writes() {
                            s.turn_writes = true;
                            s.session_writes |= always;
                        }
                        if kind.runs() {
                            // One command, the call's own: later ones are asked about (review
                            // M8 C-2).
                            s.command_permits = s.command_permits.saturating_add(1);
                        }
                    }
                    let note = match option {
                        Some(o) => format!("you chose: {}", o.name),
                        None => "you rejected it".to_string(),
                    };
                    s.transcript.set_tool_note(&tool.id, Some(note));
                }
                let reply = Reply::Permission(option.map(|o| o.id.clone()));
                self.agent_reply(session, rid, reply);
            }
            Question::Read {
                session,
                id: rid,
                path,
                line,
                limit,
                ..
            } => {
                if picked == 1 {
                    self.agent_note(session, format!("you allowed reading {path}"));
                    self.agent_serve_read(session, rid, &path, line, limit);
                } else {
                    self.agent_note(session, format!("you refused reading {path}"));
                    self.agent_reply(
                        session,
                        rid,
                        Reply::Error("the user refused the read".into()),
                    );
                }
            }
            Question::Write {
                session,
                id: rid,
                path,
                content,
                ..
            } => match picked {
                1 | 2 => {
                    if picked == 2
                        && let Some(s) = self.agents.session_mut(session)
                    {
                        s.session_writes = true;
                    }
                    self.agent_write(session, rid, path, content);
                }
                _ => {
                    self.agent_note(session, format!("you refused writing {path}"));
                    self.agent_reply(
                        session,
                        rid,
                        Reply::Error("the user refused the write".into()),
                    );
                }
            },
            Question::Keep {
                session,
                id: rid,
                path,
                content,
            } => {
                if picked == 1 {
                    self.agent_write_chosen(session, rid, path, content);
                } else {
                    // The changes kept are the user's, or another session's (review
                    // more-agents M-1).
                    let owner = self
                        .agents
                        .session(session)
                        .map(|s| Location::new(s.env.as_env_id().clone(), path.clone()))
                        .and_then(|location| self.agent_keep_owner(&location, session))
                        .and_then(|other| self.agents.session(other))
                        .map(|other| format!("{} #{}", other.name(), other.id));
                    let shown = make_visible(&path.to_string()).into_owned();
                    let (note, reply) = match owner {
                        Some(other) => (
                            format!("you kept the unsaved changes of {other} in {shown}"),
                            "the file has unsaved changes of another agent's session, which \
                             the user kept; read it again",
                        ),
                        None => (
                            format!("you kept your unsaved changes of {shown}"),
                            "the file has unsaved changes the user kept; read it again",
                        ),
                    };
                    self.agent_note(session, note);
                    self.agent_reply(session, rid, Reply::Error(reply.into()));
                }
            }
            Question::Command {
                session,
                id: rid,
                spec,
            } => match picked {
                1 | 2 => {
                    // "Allow once" runs this command only (review M8 C-2).
                    if picked == 2
                        && let Some(s) = self.agents.session_mut(session)
                    {
                        s.session_commands = true;
                    }
                    self.agent_run(session, rid, spec);
                }
                _ => {
                    self.agent_note(session, format!("you refused: {}", spec.command_line()));
                    self.agent_reply(
                        session,
                        rid,
                        Reply::Error("the user refused the command".into()),
                    );
                }
            },
            Question::SignIn {
                session,
                methods,
                command,
                sign_in,
            } => {
                let shown = methods.len().min(if sign_in.is_some() { 8 } else { 9 });
                let index = picked.checked_sub(1);
                match (
                    index.and_then(|i| methods.get(i).filter(|_| i < shown)),
                    &sign_in,
                ) {
                    (Some(method), _) => self.agent_sign_in(session, method, &command),
                    (None, Some(words)) if index == Some(shown) => {
                        self.agent_terminal_sign_in(session, words, &[], AfterSignIn::Restart);
                    }
                    _ => {
                        self.agent_note(session, "not signed in; :Agent login signs you in");
                        return;
                    }
                }
            }
            Question::TurnEnded { session, turn } => match picked {
                1 => self.agent_review(session, Some(turn)),
                2 => self.agent_accept(session, Some(turn)),
                3 => self.agent_reject(session, Some(turn)),
                _ => self.agent_note(session, format!("turn {turn}: gr or :Agent review later")),
            },
            Question::CleanStart { session, buffers } => match picked {
                1 => self.agent_save_then_send(session, buffers),
                2 => self.agent_send_now(session),
                _ => self.info("guru: not sent"),
            },
            Question::RestoreChanged {
                session,
                turn,
                path,
            } => self.agent_restore_answered(session, turn, &path, picked == 1),
            Question::Host {
                session,
                host,
                container_id,
                findings,
            } => self.agent_host_answered(session, host, container_id, findings, picked == 1),
        }
        self.agent_header(id);
    }

    /// Signs in with `method`: a method that runs in the terminal runs the agent's own
    /// program with the terminal handed over, then the session opens again.
    fn agent_sign_in(&mut self, id: SessionId, method: &AuthMethod, command: &[String]) {
        match &method.terminal_args {
            None => {
                self.agent_note(id, format!("signing in: {}", method.name));
                self.effects
                    .push(Effect::Agent(Box::new(AgentCommand::Authenticate {
                        session: id,
                        method: method.id.clone(),
                    })));
            }
            Some(args) => {
                let words: Vec<String> = command.iter().chain(args).cloned().collect();
                self.agent_terminal_sign_in(
                    id,
                    &words,
                    &method.terminal_env,
                    AfterSignIn::Open(method.id.clone()),
                );
            }
        }
    }

    /// Runs `words`, a program that signs the user in to session `id`'s agent, with the
    /// terminal handed over, in the agent's environment and project root, with the agent's
    /// variables and `extra`; `then` says what follows if it succeeds.
    fn agent_terminal_sign_in(
        &mut self,
        id: SessionId,
        words: &[String],
        extra: &[(String, String)],
        then: AfterSignIn,
    ) {
        let Some(session) = self.agents.session(id) else {
            return;
        };
        // The values go in the command's environment, never on its command line, where
        // others could read them. `ssh -t` can carry them only on its command line, so on an
        // SSH host the agent's sign-in gets only the variables the agent names for it (review
        // M8 H-5).
        let ssh = matches!(session.env.as_env_id(), EnvId::Ssh(_));
        let withheld = ssh && !session.config.environment.is_empty();
        let environment: Vec<(String, String)> = session
            .config
            .environment
            .iter()
            .filter(|_| !ssh)
            .cloned()
            .chain(extra.iter().cloned())
            .collect();
        let line = words
            .iter()
            .map(|w| shell_word(w))
            .collect::<Vec<_>>()
            .join(" ");
        let (host, root) = (session.env.clone(), session.root.clone());
        if withheld {
            let name = session.config.name.clone();
            self.agent_note(
                id,
                format!(
                    "the environment of [agents.{name}] stays off the sign-in on an SSH host, \
                     where ssh would show it to every user; set it on the host"
                ),
            );
        }
        self.agent_note(
            id,
            format!("signing in in the terminal: {}", make_visible(&line)),
        );
        self.start_agent_shell(line, environment, host, root, id, then);
    }

    /// `:Agent login`: signs in to the session's agent with its terminal method, or else its
    /// `sign_in` command, and starts the agent again once that succeeds (plan more-agents
    /// §5.3).
    fn agent_login(&mut self, id: SessionId) {
        let Some(session) = self.agents.session(id) else {
            return;
        };
        match session.state {
            SessionState::Starting => {
                self.error("guru: the agent is starting; :Agent login waits until it has started");
                return;
            }
            SessionState::Ready if session.turn.is_some() => {
                self.error("guru: the agent is working; :Agent cancel stops it");
                return;
            }
            _ => {}
        }
        if self.shell_job.is_some() {
            self.error("guru: a shell command is already running");
            return;
        }
        let name = session.config.name.clone();
        let method = session
            .auth_methods
            .iter()
            .find(|m| m.terminal_args.is_some())
            .cloned();
        let words: Vec<String> = match (&method, &session.config.sign_in) {
            (Some(method), _) => std::iter::once(session.config.command.clone())
                .chain(session.config.args.iter().cloned())
                .chain(method.terminal_args.iter().flatten().cloned())
                .collect(),
            (None, Some(sign_in)) => sign_in.clone(),
            (None, None) => {
                let name = make_visible(&name);
                self.error(format!(
                    "guru: agent {name} has no sign-in program: set sign_in in [agents.{name}]"
                ));
                return;
            }
        };
        let extra = method.map(|m| m.terminal_env).unwrap_or_default();
        // The question that waits for a sign-in is answered by this one.
        self.agents
            .questions
            .retain(|q| !(q.session() == id && matches!(q, Question::SignIn { .. })));
        if matches!(
            &self.prompt,
            Some((_, PromptPurpose::Agent(q)))
                if q.session() == id && matches!(**q, Question::SignIn { .. })
        ) {
            self.prompt = None;
            self.redraw = true;
        }
        self.agent_terminal_sign_in(id, &words, &extra, AfterSignIn::Restart);
        self.agent_header(id);
    }

    /// A sign-in that ran in the terminal succeeded: the session opens again, or the agent
    /// starts again.
    pub(super) fn agent_signed_in(&mut self, id: SessionId, then: AfterSignIn) {
        match then {
            AfterSignIn::Open(method) => {
                self.effects
                    .push(Effect::Agent(Box::new(AgentCommand::Authenticate {
                        session: id,
                        method,
                    })));
            }
            AfterSignIn::Restart => {
                self.agent_note(id, "signed in");
                self.agent_restart(id);
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // The pane.
    // ---------------------------------------------------------------------------------------

    /// The windows of the current tab page that show an agent's transcript and prompt.
    fn agent_pane_windows(
        &self,
    ) -> (
        Option<crate::core::layout::WindowId>,
        Option<crate::core::layout::WindowId>,
    ) {
        let mut transcript = None;
        let mut prompt = None;
        for id in self.window_ids() {
            let Some(buffer) = self.window_by_id(id).map(|w| w.buffer()) else {
                continue;
            };
            match self.buffers.get(buffer).map(|b| b.kind()) {
                Some(BufferKind::AgentTranscript) => transcript = transcript.or(Some(id)),
                Some(BufferKind::AgentPrompt) => prompt = prompt.or(Some(id)),
                _ => {}
            }
        }
        (transcript, prompt)
    }

    /// Shows session `id` in the pane of the current tab page, opening the pane if needed;
    /// `focus` goes to the prompt.
    fn agent_show(&mut self, id: SessionId, focus: bool) {
        self.ensure_agent_buffers(id);
        let Some((transcript, prompt)) = self
            .agents
            .session(id)
            .map(|s| (s.transcript_buffer, s.prompt_buffer))
        else {
            return;
        };
        self.agents.shown = Some(id);
        self.tab.agent_shown = Some(id);
        let previous = self.window_id();
        let (t_window, p_window) = self.agent_pane_windows();
        let t_window = match t_window {
            Some(window) => {
                let _ = self.with_window(window, |editor| {
                    editor.show_buffer(transcript, Leave::Hide, ReturnColumn::LineStart);
                });
                window
            }
            None => {
                let width =
                    (usize::from(self.screen_width) * 2 / 5).clamp(PANE_WIDTH.0, PANE_WIDTH.1);
                if !self.split_window(Direction::Row, Some(width), Some(true)) {
                    return;
                }
                self.show_buffer(transcript, Leave::Hide, ReturnColumn::LineStart);
                self.agent_window_options();
                let window = self.window_id();
                self.tab.layout.set_fixed_width(window, true);
                window
            }
        };
        let p_window = match p_window {
            Some(window) => {
                let _ = self.with_window(window, |editor| {
                    editor.show_buffer(prompt, Leave::Hide, ReturnColumn::LineStart);
                });
                window
            }
            None => {
                self.enter_window(t_window);
                if !self.split_window_at(Direction::Column, Some(PROMPT_HEIGHT), None, Some(true)) {
                    return;
                }
                self.show_buffer(prompt, Leave::Hide, ReturnColumn::LineStart);
                self.agent_window_options();
                let window = self.window_id();
                self.tab.layout.set_fixed_width(window, true);
                window
            }
        };
        self.agent_follow_end(transcript);
        self.agent_header(id);
        self.layout();
        if focus {
            self.enter_window(p_window);
        } else if self.window_by_id(previous).is_some() {
            self.enter_window(previous);
        }
        self.redraw = true;
    }

    /// Sets the options of a pane window: text wraps, and no gutter takes room.
    fn agent_window_options(&mut self) {
        for (id, value) in [
            (OptionId::Number, OptionValue::Bool(false)),
            (OptionId::RelativeNumber, OptionValue::Bool(false)),
            (OptionId::List, OptionValue::Bool(false)),
            (OptionId::Wrap, OptionValue::Bool(true)),
            (OptionId::SignColumn, OptionValue::String("no".into())),
            (OptionId::CursorLine, OptionValue::Bool(false)),
        ] {
            let _ = self.window.options_mut().set(id, value);
        }
    }

    /// Closes the pane's windows in the current tab page.
    fn agent_hide(&mut self) {
        let (transcript, prompt) = self.agent_pane_windows();
        for window in [prompt, transcript].into_iter().flatten() {
            let _ = self.close_window(window, Leave::Hide);
        }
        self.redraw = true;
    }

    /// Moves the cursor of windows showing a transcript to its end, so that it follows new
    /// text.
    fn agent_follow_end(&mut self, buffer: BufferId) {
        let Some(last) = self.buffers.get(buffer).map(|b| b.text().last_line()) else {
            return;
        };
        let windows: Vec<_> = self
            .window_ids()
            .into_iter()
            .filter(|&id| self.window_by_id(id).is_some_and(|w| w.buffer() == buffer))
            .collect();
        for id in windows {
            let _ = self.with_window(id, |editor| {
                editor.set_cursor_position(Position::new(last, ByteCol::ZERO));
            });
        }
    }

    /// Renders the transcripts that changed into their buffers, keeping windows that showed
    /// the end at the end, and starts the agent saves that wait.
    pub(super) fn collect_agent(&mut self) {
        let ids: Vec<SessionId> = self.agents.sessions.iter().map(|s| s.id).collect();
        for id in ids {
            self.ensure_agent_buffers(id);
        }
        let mut changed = Vec::new();
        for session in &mut self.agents.sessions {
            if let Some(rendered) = session.transcript.render() {
                changed.push((session.transcript_buffer, rendered));
            }
        }
        for (buffer, rendered) in changed {
            let Some(last) = self.buffers.get(buffer).map(|b| b.text().last_line()) else {
                continue;
            };
            // Windows at the end follow the text; the others stay where the user scrolled
            // them, current or not (review M8 M-1).
            let following: Vec<_> = self
                .window_ids()
                .into_iter()
                .filter(|&id| {
                    self.window_by_id(id)
                        .is_some_and(|w| w.buffer() == buffer && w.cursor().line == last)
                })
                .collect();
            if let Some(buf) = self.buffers.get_mut(buffer) {
                buf.replace_listing_end(rendered.from, &rendered.text);
            }
            self.search.texts.remove(buffer);
            let Some(last) = self.buffers.get(buffer).map(|b| b.text().last_line()) else {
                continue;
            };
            for id in following {
                let _ = self.with_window(id, |editor| {
                    editor.set_cursor_position(Position::new(last, ByteCol::ZERO));
                });
            }
            self.clamp_other_windows(buffer);
            if self.window.buffer() == buffer {
                let cursor = super::clamp_position(
                    self.buffers
                        .get(buffer)
                        .map(|b| b.text())
                        .unwrap_or(&Text::new()),
                    self.window.cursor(),
                    false,
                );
                self.set_cursor_position(cursor);
            }
            self.redraw = true;
        }
        self.next_agent_save();
    }

    /// The sessions with a question waiting, the one asked first, then in the order of the
    /// queue.
    fn agent_sessions_asking(&self) -> Vec<SessionId> {
        let asked = match &self.prompt {
            Some((_, PromptPurpose::Agent(q))) => Some(q.session()),
            _ => None,
        };
        let mut asking: Vec<SessionId> = asked.into_iter().collect();
        for question in &self.agents.questions {
            if !asking.contains(&question.session()) {
                asking.push(question.session());
            }
        }
        asking
    }

    /// Makes every session's header again, so that no tab page shows a stale one (plan
    /// more-agents §6.4).
    pub(super) fn agent_headers(&mut self) {
        let ids: Vec<SessionId> = self.agents.sessions.iter().map(|s| s.id).collect();
        for id in ids {
            self.agent_header(id);
        }
    }

    /// Writes a session's header into its transcript's name, which the status line shows,
    /// and its context into its prompt's. After its own state, the header names the other
    /// sessions that wait for an answer, as many as the pane's width allows.
    pub(super) fn agent_header(&mut self, id: SessionId) {
        let asking_sessions = self.agent_sessions_asking();
        let asking = asking_sessions.contains(&id);
        let width = (usize::from(self.screen_width) * 2 / 5).clamp(PANE_WIDTH.0, PANE_WIDTH.1);
        let Some(session) = self.agents.session(id) else {
            return;
        };
        // Short, so that the agent's name fits a narrow pane's status line.
        let mut header = format!("{} #{}", session.name(), session.id);
        if let Some(mode) = &session.mode {
            header.push_str(&format!(" [{mode}]"));
        }
        header.push_str(&format!(": {}", state_word(session, asking)));
        for other in asking_sessions.iter().filter(|s| **s != id) {
            let Some(other) = self.agents.session(*other) else {
                continue;
            };
            let more = format!(" · {} #{} waiting for you", other.name(), other.id);
            if header.chars().count() + more.chars().count() > width {
                break;
            }
            header.push_str(&more);
        }
        let context = if session.attachments.is_empty() {
            "Prompt (<CR> sends)".to_string()
        } else {
            let labels: Vec<String> = session
                .attachments
                .iter()
                .map(|a| a.label(&session.root))
                .collect();
            format!("Context: {}", labels.join(", "))
        };
        let (transcript, prompt) = (session.transcript_buffer, session.prompt_buffer);
        let mut changed = false;
        for (buffer, name) in [(transcript, &header), (prompt, &context)] {
            if let Some(buf) = self.buffers.get_mut(buffer)
                && buf.display_name() != *name
            {
                buf.set_listing_name(name);
                changed = true;
            }
        }
        if changed {
            self.redraw = true;
        }
    }

    // ---------------------------------------------------------------------------------------
    // Keys.
    // ---------------------------------------------------------------------------------------

    /// Returns `true` for the pane's own keys in Normal mode: `<CR>` in the prompt sends it,
    /// `<C-c>` in either window cancels the turn, and `gr` in the transcript reviews the turn
    /// under the cursor.
    pub(super) fn agent_takes_key(&self, key: KeyInput) -> bool {
        if self.mode != crate::core::edit::Mode::Normal || self.visual.is_some() {
            return false;
        }
        let kind = self.buffers.get(self.window.buffer()).map(|b| b.kind());
        let pending = self.parser.pending_keys();
        let modifiers = key.modifiers();
        let ctrl_c = key == KeyInput::ctrl('c');
        match kind {
            Some(BufferKind::AgentPrompt) => {
                pending.is_empty()
                    && ((key.code() == Key::Enter && !modifiers.ctrl && !modifiers.alt) || ctrl_c)
            }
            Some(BufferKind::AgentTranscript) => {
                (pending.is_empty() && ctrl_c) || (pending == "g" && key == KeyInput::char('r'))
            }
            _ => false,
        }
    }

    /// Runs a key that [`Editor::agent_takes_key`] accepted.
    pub(super) fn agent_key(&mut self, key: KeyInput) {
        self.parser.reset();
        if key == KeyInput::ctrl('c') {
            self.ex_agent("cancel", None);
        } else if key.code() == Key::Enter {
            self.ex_agent("send", None);
        } else {
            let line = self.window.cursor().line.get();
            let id = self.agents.session_of_buffer(self.window.buffer());
            // The turn under the cursor, if it changed files; else the last that did.
            let turn = id.and_then(|id| self.agents.session(id)).and_then(|s| {
                let turn = s.transcript.turn_at_line(line)?;
                s.turns
                    .iter()
                    .any(|t| t.turn == turn && t.is_open())
                    .then_some(turn)
            });
            match (id, turn) {
                (Some(id), Some(turn)) => self.agent_review(id, Some(turn)),
                (Some(id), None) => self.agent_review(id, None),
                _ => {}
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // `:Agent`.
    // ---------------------------------------------------------------------------------------

    /// `:[range]Agent {subcommand}` (design §16.4).
    pub(super) fn ex_agent(&mut self, args: &str, lines: Option<(LineIdx, LineIdx)>) {
        let mut words = args.split_whitespace();
        let action = words.next().unwrap_or("toggle");
        let rest: Vec<&str> = words.collect();
        let target = self.agent_target();
        let need = |editor: &mut Self| -> Option<SessionId> {
            if target.is_none() {
                editor.error("guru: no agent session; :Agent agents picks an agent to start");
            }
            target
        };
        match (action, rest.as_slice()) {
            ("new", []) => {
                let message = format!("guru: :Agent new needs an agent: {}", self.agent_names());
                self.error(message);
            }
            ("new", [name]) => self.agent_new(name),
            ("agents", []) => self.agent_pick(),
            ("toggle", []) => {
                let (transcript, _) = self.agent_pane_windows();
                // The tab page's session, or else the session shown last anywhere.
                let last = self
                    .agents
                    .shown
                    .filter(|id| self.agents.session(*id).is_some());
                if transcript.is_some() {
                    self.agent_hide();
                } else if let Some(id) = target.or(last) {
                    self.agent_show(id, true);
                } else {
                    self.agent_pick();
                }
            }
            ("sessions", []) => self.agent_sessions(),
            ("show", [arg]) => self.agent_show_named(arg),
            ("send", []) => {
                if let Some(id) = need(self) {
                    self.agent_send(id);
                }
            }
            ("cancel", []) => {
                if let Some(id) = need(self) {
                    self.agent_cancel(id);
                }
            }
            ("stop", []) => {
                if let Some(id) = need(self) {
                    self.agent_stop(id);
                }
            }
            ("restart", []) => {
                if let Some(id) = need(self) {
                    self.agent_restart(id);
                }
            }
            ("login", []) => {
                if let Some(id) = need(self) {
                    self.agent_login(id);
                }
            }
            ("log", []) => {
                if let Some(id) = need(self) {
                    self.effects
                        .push(Effect::Agent(Box::new(AgentCommand::ReadLog {
                            session: id,
                        })));
                }
            }
            ("mode", modes) => {
                if let Some(id) = need(self) {
                    self.agent_mode(id, modes.first().copied());
                }
            }
            ("add", []) => {
                if let Some(id) = need(self) {
                    self.agent_add(id, lines, false);
                }
            }
            ("add", ["diagnostics"]) => {
                if let Some(id) = need(self) {
                    self.agent_add(id, None, true);
                }
            }
            ("review" | "accept" | "reject", turns) => {
                let Some(id) = need(self) else {
                    return;
                };
                let turn = match turns {
                    [] => None,
                    [n] => match n.parse::<u64>() {
                        Ok(turn) => Some(turn),
                        Err(_) => {
                            self.error(format!("guru: not a turn number: {n}"));
                            return;
                        }
                    },
                    _ => {
                        self.error(format!("E488: Trailing characters: {}", turns.join(" ")));
                        return;
                    }
                };
                match action {
                    "review" => self.agent_review(id, turn),
                    "accept" => self.agent_accept(id, turn),
                    _ => self.agent_reject(id, turn),
                }
            }
            ("help", []) => {
                let _ = self.help("agent");
            }
            _ => self.error(format!("guru: unknown :Agent command: {}", args.trim())),
        }
    }

    /// `:Agent show {arg}`: a session number first, also when an agent is named with digits;
    /// else the latest session of the agent of that name (plan more-agents D25).
    fn agent_show_named(&mut self, arg: &str) {
        let numbered = arg
            .parse::<u64>()
            .ok()
            .map(SessionId)
            .filter(|id| self.agents.session(*id).is_some());
        let latest = || {
            self.agents
                .sessions
                .iter()
                .filter(|s| s.config.name == arg)
                .map(|s| s.id)
                .max_by_key(|id| id.0)
        };
        match numbered.or_else(latest) {
            Some(id) => self.agent_show(id, true),
            None if arg.parse::<u64>().is_ok() && self.agents.config.get(arg).is_none() => {
                self.error(format!("guru: no agent session {arg}"));
            }
            None => self.error(format!("guru: no session of agent {}", make_visible(arg))),
        }
    }

    /// `:Agent sessions`: picks a session to show.
    fn agent_sessions(&mut self) {
        if self.agents.sessions.is_empty() {
            self.error("guru: no agent session; :Agent agents picks an agent to start");
            return;
        }
        let items: Vec<PickerItem> = self
            .agents
            .sessions
            .iter()
            .map(|s| {
                let open = s.turns.iter().filter(|t| t.is_open()).count();
                let review = match open {
                    0 => String::new(),
                    1 => ", 1 turn to review".to_string(),
                    n => format!(", {n} turns to review"),
                };
                PickerItem {
                    text: format!(
                        "{}: {} ({}{review}) in {}",
                        s.id,
                        make_visible(s.name()),
                        state_word(s, false),
                        make_visible(
                            &Location::new(s.env.as_env_id().clone(), s.root.clone()).to_string()
                        )
                    ),
                    target: PickTarget::AgentSession(s.id.0),
                }
            })
            .collect();
        self.open_items_picker(PickerSource::AgentSessions, items);
    }

    /// A session was picked.
    pub(super) fn agent_session_picked(&mut self, id: u64) {
        self.agent_show(SessionId(id), true);
    }

    fn agent_cancel(&mut self, id: SessionId) {
        let running = self.agents.session(id).is_some_and(|s| s.turn.is_some());
        if !running {
            self.info("guru: no turn is running");
            return;
        }
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::Cancel {
                session: id,
            })));
        // Questions about the turn are answered "cancelled", as ACP asks of clients.
        self.drop_agent_questions(id);
        self.agent_note(id, "cancelling the turn");
    }

    fn agent_stop(&mut self, id: SessionId) {
        self.drop_agent_questions(id);
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::Stop { session: id })));
        if let Some(session) = self.agents.session_mut(id)
            && matches!(
                session.state,
                SessionState::Starting | SessionState::SigningIn
            )
        {
            session.state = SessionState::Ended("stopped".into());
        }
        self.agent_note(id, "stopping the agent");
        self.agent_header(id);
    }

    fn agent_mode(&mut self, id: SessionId, mode: Option<&str>) {
        let Some(session) = self.agents.session(id) else {
            return;
        };
        let modes: Vec<String> = session
            .info
            .as_ref()
            .map(|i| i.modes.iter().map(|m| m.id.clone()).collect())
            .unwrap_or_default();
        match mode {
            None if modes.is_empty() => self.info("guru: the agent offers no modes"),
            None => {
                let current = session.mode.clone().unwrap_or_default();
                let shown: Vec<String> = modes
                    .iter()
                    .map(|m| {
                        if *m == current {
                            format!("[{m}]")
                        } else {
                            m.clone()
                        }
                    })
                    .collect();
                self.info(format!("modes: {}", shown.join(" ")));
            }
            Some(mode) if !modes.iter().any(|m| m == mode) => {
                self.error(format!("guru: the agent offers no mode {mode}"));
            }
            Some(mode) => self
                .effects
                .push(Effect::Agent(Box::new(AgentCommand::SetMode {
                    session: id,
                    mode: mode.to_string(),
                }))),
        }
    }

    /// The modes of the session `:Agent` acts on that start with `word`.
    pub(super) fn agent_mode_names(&self, word: &str) -> Vec<String> {
        self.agent_target()
            .and_then(|id| self.agents.session(id))
            .and_then(|s| s.info.as_ref())
            .map(|info| {
                info.modes
                    .iter()
                    .map(|m| m.id.clone())
                    .filter(|m| m.starts_with(word))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `:[range]Agent add [diagnostics]`: attaches the current buffer, some of its lines, or
    /// its diagnostics to the next prompt.
    fn agent_add(&mut self, id: SessionId, lines: Option<(LineIdx, LineIdx)>, diagnostics: bool) {
        let buffer = self.window.buffer();
        let Some(location) = self.buffers.get(buffer).and_then(|b| b.location()).cloned() else {
            self.error("guru: :Agent add attaches a file's buffer");
            return;
        };
        let Some(env) = self.agents.session(id).map(|s| s.env.as_env_id().clone()) else {
            return;
        };
        // The agent knows a local file in its container's bind mount by its container path
        // (plan agent-protection §5.10).
        let reach = if location.env == env {
            Some(location.path.clone())
        } else if location.env.is_local() {
            self.env_info(&env)
                .and_then(|info| info.container_path(&location.path))
        } else {
            None
        };
        let attachment = if diagnostics {
            let location = match &reach {
                Some(path) => Location::new(env, path.clone()),
                None => location,
            };
            let list: Vec<String> = self
                .lsp
                .diagnostics
                .get(&buffer)
                .map(|d| {
                    d.all()
                        .into_iter()
                        .map(|d| {
                            format!(
                                "{}:{}: {}: {}",
                                location.path,
                                d.start.line.get() + 1,
                                d.severity.word(),
                                d.summary()
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            if list.is_empty() {
                self.info("guru: the buffer has no diagnostics");
                return;
            }
            Attachment::Diagnostics {
                location,
                text: list.join("\n"),
            }
        } else {
            Attachment::File {
                location,
                lines: lines.map(|(a, b)| (a.get() + 1, b.get() + 1)),
                reach,
            }
        };
        let Some(session) = self.agents.session_mut(id) else {
            return;
        };
        let label = attachment.label(&session.root);
        if !session.attachments.contains(&attachment) {
            session.attachments.push(attachment);
        }
        self.info(format!("guru: attached {label}"));
        self.agent_header(id);
    }

    // ---------------------------------------------------------------------------------------
    // Sending.
    // ---------------------------------------------------------------------------------------

    /// `:Agent send`: sends the prompt, once project buffers with unsaved changes are saved
    /// or the user chose to send anyway (design §16.5).
    fn agent_send(&mut self, id: SessionId) {
        let Some(session) = self.agents.session(id) else {
            return;
        };
        match &session.state {
            SessionState::Ready => {}
            SessionState::Starting | SessionState::SigningIn => {
                self.error("guru: the agent is not ready yet");
                return;
            }
            SessionState::Failed(_) | SessionState::Ended(_) => {
                self.error("guru: the agent is not running; :Agent restart starts it again");
                return;
            }
        }
        if session.turn.is_some() {
            self.error("guru: the agent is working; :Agent cancel stops it");
            return;
        }
        let empty = self
            .buffers
            .get(session.prompt_buffer)
            .is_none_or(|b| b.text().contents().trim().is_empty());
        if empty && session.attachments.is_empty() {
            self.error("guru: the prompt is empty");
            return;
        }
        let (env, root) = (session.env.as_env_id().clone(), session.root.clone());
        // Local buffers of files in a container's bind mount count too (plan
        // agent-protection §5.10).
        let info = self.env_info(&env);
        let in_project = |l: &Location| {
            let path = if l.env == env {
                Some(std::borrow::Cow::Borrowed(&l.path))
            } else if l.env.is_local() {
                info.and_then(|i| i.container_path(&l.path))
                    .map(std::borrow::Cow::Owned)
            } else {
                None
            };
            path.is_some_and(|p| crate::core::tree::is_within(&p, &root))
        };
        let unsaved: Vec<BufferId> = self
            .buffers
            .iter()
            .filter(|(_, b)| b.is_modified() && b.location().is_some_and(in_project))
            .map(|(id, _)| id)
            .collect();
        if unsaved.is_empty() {
            self.agent_send_now(id);
        } else {
            self.agents.questions.push_front(Question::CleanStart {
                session: id,
                buffers: unsaved,
            });
        }
    }

    /// Sends the prompt as it is.
    pub(super) fn agent_send_now(&mut self, id: SessionId) {
        let Some(session) = self.agents.session(id) else {
            return;
        };
        if session.state != SessionState::Ready || session.turn.is_some() {
            return;
        }
        let prompt_buffer = session.prompt_buffer;
        let text = self
            .buffers
            .get(prompt_buffer)
            .map(|b| b.text().contents())
            .unwrap_or_default();
        let attachments = session.attachments.clone();
        let root = session.root.clone();
        let mut blocks = Vec::new();
        if !text.trim().is_empty() {
            blocks.push(PromptBlock::Text(text.clone()));
        }
        let mut labels = Vec::new();
        for attachment in &attachments {
            labels.push(attachment.label(&root));
            match attachment {
                Attachment::File {
                    location,
                    lines,
                    reach,
                } => {
                    let content = self.buffer_content(location);
                    let text = content.map(|content| match lines {
                        Some((first, last)) => select_lines(
                            &content,
                            u32::try_from(*first).ok(),
                            u32::try_from(last.saturating_sub(*first) + 1).ok(),
                        ),
                        None => content,
                    });
                    blocks.push(match (text, reach) {
                        (Some(text), Some(path)) => PromptBlock::Resource {
                            path: path.clone(),
                            lines: *lines,
                            text,
                        },
                        (None, Some(path)) => PromptBlock::Link {
                            path: path.clone(),
                            name: relative(&root, path),
                        },
                        // Never a link the agent cannot follow.
                        (text, None) => PromptBlock::Text(unreachable_file(location, *lines, text)),
                    });
                }
                Attachment::Diagnostics { location, text } => {
                    blocks.push(PromptBlock::Text(format!(
                        "Diagnostics of {}:\n{text}",
                        relative(&root, &location.path)
                    )));
                }
            }
        }
        let Some(session) = self.agents.session_mut(id) else {
            return;
        };
        session.last_turn += 1;
        let turn = session.last_turn;
        session.turn = Some(turn);
        session.turn_writes = false;
        session.command_permits = 0;
        session.attachments.clear();
        session.transcript.push(Entry::Message {
            turn,
            speaker: Speaker::User,
            text: text.trim_end().to_string(),
            attachments: labels,
        });
        self.effects
            .push(Effect::Agent(Box::new(AgentCommand::Prompt {
                session: id,
                turn,
                blocks,
            })));
        self.agent_clear_prompt(prompt_buffer);
        self.agent_note_overlaps(id);
        self.agent_header(id);
    }

    /// A turn of session `id` started: if another session's turn runs in the same project
    /// (the same environment, and one root within the other), both transcripts say so.
    /// Nothing is locked (plan more-agents D16).
    fn agent_note_overlaps(&mut self, id: SessionId) {
        let Some(session) = self.agents.session(id) else {
            return;
        };
        let (env, root) = (session.env.clone(), session.root.clone());
        let others: Vec<(SessionId, String)> = self
            .agents
            .sessions
            .iter()
            .filter(|s| s.id != id && s.turn.is_some() && s.env == env)
            .filter(|s| {
                crate::core::tree::is_within(&s.root, &root)
                    || crate::core::tree::is_within(&root, &s.root)
            })
            .map(|s| (s.id, format!("{} #{}", s.name(), s.id)))
            .collect();
        let me = format!("{} #{}", session.name(), session.id);
        for (other, name) in others {
            self.agent_note(id, format!("{name} is also working in this project"));
            self.agent_note(other, format!("{me} is also working in this project"));
        }
    }

    /// Empties the prompt as one undoable change, so that `u` brings the text back.
    fn agent_clear_prompt(&mut self, buffer: BufferId) {
        let Some(len) = self.buffers.get(buffer).map(|b| b.text().len_bytes()) else {
            return;
        };
        if len == 0 {
            return;
        }
        let edit = crate::core::text::Edit::delete(
            crate::core::text::ByteIdx::new(0)..crate::core::text::ByteIdx::new(len),
        );
        let _ = self.apply_transactions(
            buffer,
            vec![crate::core::text::Transaction::new(vec![edit])],
            crate::core::text::Bias::Left,
        );
    }
}

/// Why a path is risky, for the question about it.
fn place_risk(place: &Place, root: &EnvPath) -> String {
    match place {
        Place::Inside => String::new(),
        Place::Outside => format!(
            ", outside the project {root}. No permission covers files outside the project: they \
             may hold keys, or shell startup files that run code."
        ),
        Place::Protected(dir) => {
            let why = match dir.as_str() {
                ".git" => "Git's hooks and configuration run code",
                ".guru" => "guru's project configuration can run commands",
                ".devcontainer" => "the development container's definition runs commands",
                _ => "its files can run code",
            };
            format!(", in {dir}/ of the project: {why}. No permission covers it.")
        }
    }
}

/// A word quoted for a POSIX shell if it needs it.
fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./=:,+@%".contains(&b));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}
