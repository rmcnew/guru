//! Agent edits (design §16.5, plan M8.4): an agent's writes go into buffers, as one undo step
//! each, and are saved through the file service; each turn keeps the files' content from
//! before its first write, so that the user can review the turn in diff mode, accept it, or
//! reject it.
//!
//! A write to a file with unsaved changes of the user's asks which version to keep. A write
//! to a file that is not loaded loads it first. Saves wait for each other, and for the
//! user's, in a queue; the agent hears that its write succeeded once the file is written.
//! Rejecting a turn puts each file back as it was before the turn, as one undo step, and
//! saves it; a file the turn created is deleted. A file that changed after the agent wrote it
//! is restored only if the user says so, and one that cannot be restored keeps its record, so
//! that rejecting again tries again.
//!
//! A file in a container's verified bind mount may also be open on this machine, under its
//! local name (plan agent-protection §5.10): unsaved changes in that buffer count as the
//! user's for writes and rejects. The buffer takes each text an agent save writes there, as
//! one undo step (once the user chooses to replace changes of theirs), is marked as matching
//! the file once that save is done, so that the change raises no W11 or W12 question, and
//! goes with the file when a rejected turn deletes it. Until then, or if the save fails, the
//! text it took is the agent's.
//!
//! Several agents may work in one project (plan more-agents §6.5): an agent's unsaved change
//! belongs to its session, and only while the buffer is at the revision its write left; after
//! an edit of the user's, or an undo, it is the user's (D24). A write over another's unsaved
//! change asks, naming whose it is; a write to a buffer whose save for another session runs or
//! waits waits for it. A turn's record of a file names the sessions that wrote it after the
//! turn, so that rejecting the turn asks before it restores, naming them.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::core::agent::protocol::{Reply, RequestId, SessionId};
use crate::core::buffer::{BufferId, BufferKind, LoadState, Revision};
use crate::core::diff::{DiffOptions, diff_texts, line_count};
use crate::core::event::Effect;
use crate::core::location::{EnvPath, Location};
use crate::core::options::{OptionId, OptionValue};
use crate::core::text::{Bias, ByteIdx, Edit, LineIdx, Text, Transaction};
use crate::core::tree::TreeOperation;

use super::Editor;
use super::agent::{Question, relative};
use super::buflist::{Removal, ReturnColumn};
use super::files::{AfterWrite, WriteSpec};
use super::windows::Leave;
use crate::core::text::make_visible;

/// A file a turn wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FileRecord {
    pub(super) location: Location,
    /// The file's content before the turn's first write to it, or `None` if the turn created
    /// it.
    pub(super) before: Option<String>,
    /// What the agent wrote last.
    pub(super) written: String,
    /// The sessions and turns of other agents that wrote the file after this turn did.
    pub(super) later: Vec<(SessionId, u64)>,
}

/// The files a turn wrote, until the user accepts or rejects them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TurnRecord {
    pub(super) turn: u64,
    pub(super) files: Vec<FileRecord>,
}

impl TurnRecord {
    /// The turn still has changes to review.
    pub(super) fn is_open(&self) -> bool {
        !self.files.is_empty()
    }
}

/// A change that waits for its file to be read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Waiting {
    /// An agent's write.
    Write {
        session: SessionId,
        id: RequestId,
        path: EnvPath,
        content: String,
    },
    /// The restoring of a file of a rejected turn.
    Restore {
        session: SessionId,
        turn: u64,
        location: Location,
    },
}

/// What a save of the agent queue is for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SavePurpose {
    /// An agent's write, which the agent hears about once it is saved.
    Write { session: SessionId, id: RequestId },
    /// A file of a rejected turn, restored.
    Restore {
        session: SessionId,
        turn: u64,
        location: Location,
    },
    /// A buffer the user chose to save before sending a prompt (design §16.5).
    CleanStart { session: SessionId },
}

impl SavePurpose {
    /// The session the save is for.
    fn session(&self) -> SessionId {
        match self {
            SavePurpose::Write { session, .. }
            | SavePurpose::Restore { session, .. }
            | SavePurpose::CleanStart { session } => *session,
        }
    }
}

/// A save in the agent queue.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Save {
    buffer: BufferId,
    purpose: SavePurpose,
}

/// A prompt that waits for the buffers saved before it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CleanStart {
    remaining: HashSet<BufferId>,
    failed: bool,
}

/// Whose unsaved change a buffer holds (plan more-agents D24): the session whose write put
/// it there, while the buffer is at the revision that write left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct AgentChange {
    session: SessionId,
    revision: Revision,
}

/// The agent edits in progress.
#[derive(Debug, Default)]
pub(super) struct EditState {
    /// Changes waiting for their buffers to be read.
    waiting: Vec<(BufferId, Waiting)>,
    /// Changes waiting for another session's save of their buffer to end (plan more-agents
    /// D24): a write, which is checked again then, or a restore that was decided on, which
    /// goes on.
    blocked: Vec<(BufferId, Waiting)>,
    /// Saves waiting their turn.
    saves: VecDeque<Save>,
    /// The save the file service carries out.
    saving: Option<Save>,
    /// Buffers whose changes are an agent session's own, not yet saved: another write of that
    /// session's to them asks nothing. A buffer whose save failed stays here, its changes
    /// still the session's (review M8 H-4) while the buffer is at the revision they left.
    agent_changed: HashMap<BufferId, AgentChange>,
    /// Files of rejected turns being deleted, which those turns created.
    removing: Vec<(SessionId, u64, Location)>,
    /// The prompts waiting for the buffers saved before them, one for each session (review
    /// M8 M-5).
    clean_starts: HashMap<SessionId, CleanStart>,
    /// Local buffers of files in a container's bind mount that took the text an agent save
    /// writes there: each is marked as matching the file once the last save of that file is
    /// done, and its file is not checked for changes until then.
    mirrors: Vec<Mirror>,
    /// The review buffers, with the session, turn, and file each shows from before the turn:
    /// a second review of one goes to its tab page (review more-agents L-4).
    reviews: HashMap<BufferId, (SessionId, u64, Location)>,
}

/// A local buffer that follows a save through a container's bind mount.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mirror {
    /// The container's buffer, whose save writes the file.
    saving: BufferId,
    /// The local buffer of the same file.
    local: BufferId,
    /// The text the local buffer took: while it still holds it, its changes are the agent's.
    text: String,
    /// The session whose save put the text there.
    session: SessionId,
}

/// The lines added and removed when `old` becomes `new`.
pub(super) fn line_change(old: &str, new: &str) -> (usize, usize) {
    let (old, new) = (Text::from(old), Text::from(new));
    match diff_texts(&old, &new, &DiffOptions::default()) {
        Ok(hunks) => hunks.iter().fold((0, 0), |(added, removed), hunk| {
            (added + hunk.after.len(), removed + hunk.before.len())
        }),
        Err(_) => (line_count(&new), line_count(&old)),
    }
}

/// The edits that turn `old` into `new` line by line, so that marks and cursors on lines that
/// stay keep their places; one edit replacing everything if the texts are too large to
/// compare.
fn edits_between(old: &Text, new: &Text) -> Vec<Edit> {
    let whole = || {
        vec![Edit::new(
            ByteIdx::new(0)..ByteIdx::new(old.len_bytes()),
            new.contents(),
        )]
    };
    let Ok(hunks) = diff_texts(old, new, &DiffOptions::default()) else {
        return whole();
    };
    let replacements: Vec<(usize, usize, Vec<String>)> = hunks
        .iter()
        .map(|hunk| {
            let lines = hunk
                .after
                .clone()
                .filter_map(|l| new.line(LineIdx::new(l)).map(|s| s.to_string()))
                .collect();
            (hunk.before.start, hunk.before.len(), lines)
        })
        .collect();
    super::diff::replacement_edits(old, &replacements).unwrap_or_else(whole)
}

impl Editor {
    // ---------------------------------------------------------------------------------------
    // Writes.
    // ---------------------------------------------------------------------------------------

    /// The buffer whose file is `location`.
    pub(super) fn agent_buffer_of(&self, location: &Location) -> Option<BufferId> {
        self.buffers
            .iter()
            .find(|(_, b)| b.location() == Some(location))
            .map(|(id, _)| id)
    }

    /// The local name of `location`, a file in a container's verified bind mount (plan
    /// agent-protection §5.10).
    pub(super) fn agent_local_name(&self, location: &Location) -> Option<Location> {
        if location.env.is_local() {
            return None;
        }
        let local = self.env_info(&location.env)?.local_path(&location.path)?;
        Some(Location::local(local))
    }

    /// The local buffer of `location`, a file in a container's bind mount, if it is read or
    /// new.
    fn agent_loaded_mirror(&self, location: &Location) -> Option<BufferId> {
        let mirror = self.agent_buffer_of(&self.agent_local_name(location)?)?;
        let loaded = self
            .buffers
            .get(mirror)
            .is_some_and(|b| matches!(b.load_state(), LoadState::Loaded | LoadState::New));
        loaded.then_some(mirror)
    }

    /// The session whose unsaved change `buffer` holds, if its changes are an agent's: the
    /// buffer is still at the revision that session's write left (plan more-agents D24).
    pub(super) fn agent_owner(&self, buffer: BufferId) -> Option<SessionId> {
        let change = self.agents.edits.agent_changed.get(&buffer)?;
        let buf = self.buffers.get(buffer)?;
        (buf.revision() == change.revision).then_some(change.session)
    }

    /// Records that the unsaved change of `buffer`, as it is now, is `session`'s.
    fn agent_mark_changed(&mut self, buffer: BufferId, session: SessionId) {
        if let Some(revision) = self.buffers.get(buffer).map(|b| b.revision()) {
            self.agents
                .edits
                .agent_changed
                .insert(buffer, AgentChange { session, revision });
        }
    }

    /// The buffer of `location`, if it has unsaved changes that are not `session`'s own, with
    /// whose they are (`None`: the user's).
    pub(super) fn agent_changed_buffer(
        &self,
        location: &Location,
        session: SessionId,
    ) -> Option<(BufferId, Option<SessionId>)> {
        let buffer = self.agent_buffer_of(location)?;
        let owner = self.agent_owner(buffer);
        let changed =
            self.buffers.get(buffer).is_some_and(|b| b.is_modified()) && owner != Some(session);
        changed.then_some((buffer, owner))
    }

    /// Whose unsaved changes a write of `session` to `location` would replace: another
    /// session's, in the file's buffer or in its local buffer, or `None`, the user's.
    pub(super) fn agent_keep_owner(
        &self,
        location: &Location,
        session: SessionId,
    ) -> Option<SessionId> {
        let in_buffer = self.agent_changed_buffer(location, session);
        let mirror = self.agent_changed_mirror(location, session);
        in_buffer
            .and_then(|(_, owner)| owner)
            .or(mirror.and_then(|(_, owner)| owner))
    }

    /// The local buffer of `location`, a file in a container's bind mount, if it has unsaved
    /// changes that are not `session`'s own, with whose they are (`None`: the user's).
    /// Agents never write local buffers, and the text an agent save left in one is that
    /// agent's.
    pub(super) fn agent_changed_mirror(
        &self,
        location: &Location,
        session: SessionId,
    ) -> Option<(BufferId, Option<SessionId>)> {
        let mirror = self.agent_loaded_mirror(location)?;
        let owner = self.agent_owner(mirror);
        let changed =
            self.buffers.get(mirror).is_some_and(|b| b.is_modified()) && owner != Some(session);
        changed.then_some((mirror, owner))
    }

    /// Puts `content`, which the save of `buffer` is about to write to `location`, into the
    /// local buffer of the same file (review agent-protection M-1), as one undo step: the
    /// user chose to replace unsaved changes there, if it had any. It is marked as matching
    /// the file once the save is done; until then, its text is the agent's.
    fn agent_follow_mirror(
        &mut self,
        buffer: BufferId,
        location: &Location,
        content: &str,
        session: SessionId,
    ) {
        let Some(local) = self.agent_loaded_mirror(location) else {
            return;
        };
        if self.set_buffer_content(local, content).is_err() {
            return;
        }
        let Some(buf) = self.buffers.get(local) else {
            return;
        };
        let modified = buf.is_modified();
        let text = buf
            .location()
            .and_then(|l| self.buffer_content(l))
            .unwrap_or_else(|| content.to_string());
        if modified {
            self.agent_mark_changed(local, session);
        } else {
            self.agents.edits.agent_changed.remove(&local);
        }
        self.agents.edits.mirrors.push(Mirror {
            saving: buffer,
            local,
            text,
            session,
        });
    }

    /// Whether a save of `buffer` for a session other than `session` runs or waits in the
    /// agent queue: a write of `session`'s waits for it (plan more-agents D24).
    fn agent_other_save_pending(&self, buffer: BufferId, session: SessionId) -> bool {
        let others = |save: &Save| save.buffer == buffer && save.purpose.session() != session;
        self.agents.edits.saving.as_ref().is_some_and(others)
            || self.agents.edits.saves.iter().any(others)
    }

    /// The writes that waited for other sessions' saves of `buffer` go on, once none is left
    /// for them.
    fn agent_unblock(&mut self, buffer: BufferId) {
        if !self.agents.edits.blocked.iter().any(|(b, _)| *b == buffer) {
            return;
        }
        let blocked = std::mem::take(&mut self.agents.edits.blocked);
        let mut ready = Vec::new();
        for (b, change) in blocked {
            let session = match &change {
                Waiting::Write { session, .. } | Waiting::Restore { session, .. } => *session,
            };
            if b == buffer && !self.agent_other_save_pending(b, session) {
                ready.push(change);
            } else {
                self.agents.edits.blocked.push((b, change));
            }
        }
        // Each waits again if a change before it started another save of the buffer.
        for change in ready {
            match change {
                Waiting::Write {
                    session,
                    id,
                    path,
                    content,
                } => self.agent_write(session, id, path, content),
                Waiting::Restore {
                    session,
                    turn,
                    location,
                } => self.agent_restore_now(session, turn, &location),
            }
        }
    }

    /// Carries out an agent's write that the user chose over unsaved changes in its file's
    /// buffers. If another session's save of the file started since the question was asked,
    /// the write waits for it to end, and is then checked again, so that a change left
    /// unsaved by a failed save is asked about (review more-agents M-1).
    pub(super) fn agent_write_chosen(
        &mut self,
        session: SessionId,
        id: RequestId,
        path: EnvPath,
        content: String,
    ) {
        let buffer = self
            .agents
            .session(session)
            .map(|s| Location::new(s.env.as_env_id().clone(), path.clone()))
            .and_then(|location| self.agent_buffer_of(&location));
        match buffer {
            Some(buffer) if self.agent_other_save_pending(buffer, session) => {
                self.agents.edits.blocked.push((
                    buffer,
                    Waiting::Write {
                        session,
                        id,
                        path,
                        content,
                    },
                ));
            }
            _ => self.agent_write_over(session, id, path, content),
        }
    }

    /// Whether a save of `buffer` runs or waits in the agent queue.
    fn agent_save_pending(&self, buffer: BufferId) -> bool {
        self.agents
            .edits
            .saving
            .as_ref()
            .is_some_and(|s| s.buffer == buffer)
            || self.agents.edits.saves.iter().any(|s| s.buffer == buffer)
    }

    /// Whether `buffer` is a local buffer waiting for an agent's save of its file: a change
    /// of the file is that save, not someone else's.
    pub(super) fn agent_mirror_waits(&self, buffer: BufferId) -> bool {
        self.agents.edits.mirrors.iter().any(|m| m.local == buffer)
    }

    /// The save of `saved` is done: the local buffers that took its text match the file now.
    fn agent_mirrors_saved(&mut self, saved: BufferId, result: &Result<(), String>) {
        // Another save of the same buffer writes the file again: they wait for the last.
        if self.agent_save_pending(saved) {
            return;
        }
        let (done, rest): (Vec<Mirror>, Vec<Mirror>) =
            std::mem::take(&mut self.agents.edits.mirrors)
                .into_iter()
                .partition(|m| m.saving == saved);
        self.agents.edits.mirrors = rest;
        if result.is_err() {
            // Nothing was written: the buffer keeps the text as a change, with the user's
            // own a step back in its history. It is the agent's while the buffer holds it
            // (review agent-protection M-1); edits made since are the user's. A record of
            // another session's is that session's to end (review more-agents L-2).
            for mirror in done {
                let unchanged = self
                    .buffers
                    .get(mirror.local)
                    .and_then(|b| b.location())
                    .and_then(|l| self.buffer_content(l))
                    .is_some_and(|text| text == mirror.text);
                let its_own = self
                    .agents
                    .edits
                    .agent_changed
                    .get(&mirror.local)
                    .is_some_and(|change| change.session == mirror.session);
                if !unchanged && its_own && !self.agent_mirror_waits(mirror.local) {
                    self.agents.edits.agent_changed.remove(&mirror.local);
                }
            }
            return;
        }
        let Some(saved_buf) = self.buffers.get(saved) else {
            return;
        };
        let fingerprint = saved_buf.file().fingerprint;
        let written = saved_buf
            .location()
            .cloned()
            .and_then(|l| self.buffer_content(&l));
        for mirror in done {
            let same = self
                .buffers
                .get(mirror.local)
                .and_then(|b| b.location())
                .cloned()
                .and_then(|l| self.buffer_content(&l))
                .is_some_and(|text| Some(text) == written);
            let Some(buf) = self.buffers.get_mut(mirror.local) else {
                continue;
            };
            // What the save wrote is what the buffer last read: the file watcher compares
            // with it, and its contents decide where the times differ.
            let mut file = *buf.file();
            file.fingerprint = fingerprint;
            buf.set_file(file);
            buf.set_seen(None);
            // Only text that is the file's is marked saved: edits made while the save ran
            // stay changes, and they are the user's.
            if same {
                buf.undo_tree_mut().mark_saved();
            }
            self.redraw = true;
            if !self.agent_mirror_waits(mirror.local) {
                self.agents.edits.agent_changed.remove(&mirror.local);
            }
        }
    }

    /// Removes the local buffer of `location`, a file of a rejected turn that is deleted or
    /// was never made, with the file's buffer in the container (review agent-protection
    /// M-1).
    fn agent_remove_mirror(&mut self, location: &Location) {
        let Some(local) = self
            .agent_local_name(location)
            .and_then(|l| self.agent_buffer_of(&l))
        else {
            return;
        };
        self.remove_buffer(local, Removal::Delete, true);
        self.agents.edits.agent_changed.remove(&local);
        self.agents.edits.mirrors.retain(|m| m.local != local);
    }

    /// Carries out an agent's write that the user allowed: into the file's buffer, read first
    /// if needed, asking first if the buffer has unsaved changes of the user's.
    pub(super) fn agent_write(
        &mut self,
        session: SessionId,
        id: RequestId,
        path: EnvPath,
        content: String,
    ) {
        let Some(env) = self
            .agents
            .session(session)
            .map(|s| s.env.as_env_id().clone())
        else {
            return;
        };
        let location = Location::new(env, path.clone());
        let buffer = match self.agent_buffer_of(&location) {
            Some(buffer) => buffer,
            None => self.add_buffer(Some(location.clone()), None),
        };
        let Some(buf) = self.buffers.get(buffer) else {
            return;
        };
        match buf.load_state() {
            LoadState::Loaded | LoadState::New => {
                // Another session's save of the file runs or waits: this write waits for it,
                // and then asks only if that change is still unsaved (plan more-agents D24).
                if self.agent_other_save_pending(buffer, session) {
                    self.agents.edits.blocked.push((
                        buffer,
                        Waiting::Write {
                            session,
                            id,
                            path,
                            content,
                        },
                    ));
                    return;
                }
                let theirs = self.agent_changed_buffer(&location, session).is_some()
                    || self.agent_changed_mirror(&location, session).is_some();
                if theirs {
                    self.agents.questions.push_back(Question::Keep {
                        session,
                        id,
                        path,
                        content,
                    });
                } else {
                    self.agent_write_over(session, id, path, content);
                }
            }
            LoadState::NotLoaded | LoadState::Loading { .. } => {
                if let Some(effect) = self.start_load(buffer) {
                    self.effects.push(effect);
                }
                self.agents.edits.waiting.push((
                    buffer,
                    Waiting::Write {
                        session,
                        id,
                        path,
                        content,
                    },
                ));
            }
            LoadState::Failed | LoadState::NoFile => {
                self.agent_reply(
                    session,
                    id,
                    Reply::Error(format!("guru could not read {path}")),
                );
            }
        }
    }

    /// Puts an agent's content into the buffer of `path`, which is read, and queues its save.
    pub(super) fn agent_write_over(
        &mut self,
        session: SessionId,
        id: RequestId,
        path: EnvPath,
        content: String,
    ) {
        let Some(s) = self.agents.session(session) else {
            return;
        };
        let turn = s.turn.unwrap_or(s.last_turn);
        let location = Location::new(s.env.as_env_id().clone(), path.clone());
        let Some(buffer) = self.agent_buffer_of(&location) else {
            self.agent_reply(
                session,
                id,
                Reply::Error(format!("guru could not read {path}")),
            );
            return;
        };
        let state = self.buffers.get(buffer).map(|b| b.load_state());
        if !matches!(state, Some(LoadState::Loaded | LoadState::New)) {
            self.agent_reply(
                session,
                id,
                Reply::Error(format!("guru could not read {path}")),
            );
            return;
        }
        // The turn's first write of the file records what it was.
        let recorded = self
            .agents
            .session(session)
            .and_then(|s| s.turns.iter().find(|t| t.turn == turn))
            .is_some_and(|t| t.files.iter().any(|f| f.location == location));
        let before = (!recorded).then(|| match state {
            Some(LoadState::New) => None,
            _ => self.buffer_content(&location),
        });
        match self.set_buffer_content(buffer, &content) {
            Err(error) => {
                self.agent_reply(session, id, Reply::Error(error));
                return;
            }
            Ok(changed) => {
                // What the file holds, as the buffer gives it: a DOS file's line breaks are
                // the buffer's (review M8 H-4).
                let written = self
                    .buffer_content(&location)
                    .unwrap_or_else(|| content.clone());
                let new_file = state == Some(LoadState::New);
                let modified = self.buffers.get(buffer).is_some_and(|b| b.is_modified());
                if !changed && !modified && !new_file {
                    // Nothing to save. A write that changed nothing is not one of the turn's,
                    // unless the turn wrote the file before.
                    if recorded {
                        self.agent_record(session, turn, &location, None, &written);
                    }
                    // The file holds the agent's text already.
                    self.agent_follow_mirror(buffer, &location, &written, session);
                    self.agent_mirrors_saved(buffer, &Ok(()));
                    self.agent_reply(session, id, Reply::Written);
                    return;
                }
                self.agent_record(session, turn, &location, before, &written);
                self.agent_follow_mirror(buffer, &location, &written, session);
            }
        }
        self.agent_mark_changed(buffer, session);
        self.agents.edits.saves.push_back(Save {
            buffer,
            purpose: SavePurpose::Write { session, id },
        });
        self.next_agent_save();
    }

    /// Records a write of a turn's: `before` is the file's content before the turn, if this
    /// is the turn's first write of the file.
    fn agent_record(
        &mut self,
        session: SessionId,
        turn: u64,
        location: &Location,
        before: Option<Option<String>>,
        written: &str,
    ) {
        let Some(s) = self.agents.session_mut(session) else {
            return;
        };
        if !s.turns.iter().any(|t| t.turn == turn) {
            s.turns.push(super::agent_edit::TurnRecord {
                turn,
                files: Vec::new(),
            });
        }
        let Some(record) = s.turns.iter_mut().find(|t| t.turn == turn) else {
            return;
        };
        match record.files.iter_mut().find(|f| f.location == *location) {
            Some(file) => written.clone_into(&mut file.written),
            None => record.files.push(FileRecord {
                location: location.clone(),
                before: before.unwrap_or_default(),
                written: written.to_string(),
                later: Vec::new(),
            }),
        }
        self.agent_record_later(session, turn, location);
    }

    /// Session `session` wrote `location` in turn `turn`: the open turns of other sessions
    /// that changed the file record it, and both transcripts say so, once.
    fn agent_record_later(&mut self, session: SessionId, turn: u64, location: &Location) {
        let Some(me) = self
            .agents
            .session(session)
            .map(|s| format!("{} #{}", s.config.name, s.id))
        else {
            return;
        };
        let mut noted = Vec::new();
        for other in self.agents.sessions.iter_mut().filter(|s| s.id != session) {
            for record in &mut other.turns {
                let Some(file) = record.files.iter_mut().find(|f| f.location == *location) else {
                    continue;
                };
                if !file.later.contains(&(session, turn)) {
                    file.later.push((session, turn));
                    noted.push((
                        other.id,
                        format!("{} #{}", other.config.name, other.id),
                        record.turn,
                    ));
                }
            }
        }
        let path = make_visible(&location.path.to_string()).into_owned();
        for (other, name, other_turn) in noted {
            self.agent_note(
                other,
                format!("{me} wrote {path}, which your turn {other_turn} changed"),
            );
            self.agent_note(
                session,
                format!("{path} was changed by turn {other_turn} of {name}, not yet accepted"),
            );
        }
    }

    /// Makes a buffer's text `content`, a file's content, as one undo step that changes only
    /// the lines that differ; its 'endofline' follows the content. Returns whether anything
    /// changed.
    pub(super) fn set_buffer_content(
        &mut self,
        buffer: BufferId,
        content: &str,
    ) -> Result<bool, String> {
        let Some(buf) = self.buffers.get(buffer) else {
            return Err("the buffer is gone".to_string());
        };
        let modifiable = buf
            .options()
            .get(OptionId::Modifiable)
            .is_none_or(|v| *v == OptionValue::Bool(true));
        if !modifiable {
            return Err(format!("{} is not modifiable", buf.display_name()));
        }
        let dos = matches!(
            buf.options().get(OptionId::FileFormat),
            Some(OptionValue::String(ff)) if ff == "dos"
        );
        // Buffer text has no carriage returns where a DOS file's lines end (design D32).
        let content = if dos {
            std::borrow::Cow::Owned(content.replace("\r\n", "\n"))
        } else {
            std::borrow::Cow::Borrowed(content)
        };
        let (body, final_newline) = match content.strip_suffix('\n') {
            Some(body) => (body, true),
            None => (content.as_ref(), false),
        };
        let was = self.save_format(buffer, None).map(|f| f.final_newline);
        if let Some(buf) = self.buffers.get_mut(buffer) {
            let options = buf.options_mut();
            if final_newline {
                let _ = options.set(OptionId::EndOfLine, OptionValue::Bool(true));
            } else if !body.is_empty() {
                let _ = options.set(OptionId::EndOfLine, OptionValue::Bool(false));
                let _ = options.set(OptionId::FixEndOfLine, OptionValue::Bool(false));
            }
        }
        let old = match self.buffers.get(buffer) {
            Some(buf) => buf.text().clone(),
            None => return Err("the buffer is gone".to_string()),
        };
        let new = Text::from(body);
        let same = old.len_bytes() == new.len_bytes() && old.contents() == body;
        if !same {
            let edits = edits_between(&old, &new);
            self.apply_transactions(buffer, vec![Transaction::new(edits)], Bias::Left);
            self.clamp_other_windows(buffer);
            if self.window.buffer() == buffer {
                let text = self
                    .buffers
                    .get(buffer)
                    .map(|b| b.text().clone())
                    .unwrap_or_default();
                let cursor = super::clamp_position(&text, self.window.cursor(), false);
                self.set_cursor_position(cursor);
            }
            self.redraw = true;
        }
        let now = self.save_format(buffer, None).map(|f| f.final_newline);
        Ok(!same || was != now)
    }

    /// A buffer was read (or could not be): the agent changes waiting for it go on.
    pub(super) fn agent_buffer_read(&mut self, buffer: BufferId) {
        if !self.agents.edits.waiting.iter().any(|(b, _)| *b == buffer) {
            return;
        }
        let waiting = std::mem::take(&mut self.agents.edits.waiting);
        let (ready, rest): (Vec<_>, Vec<_>) = waiting.into_iter().partition(|(b, _)| *b == buffer);
        self.agents.edits.waiting = rest;
        let read = self
            .buffers
            .get(buffer)
            .is_some_and(|b| matches!(b.load_state(), LoadState::Loaded | LoadState::New));
        for (_, change) in ready {
            match change {
                Waiting::Write {
                    session,
                    id,
                    path,
                    content,
                } => {
                    if read {
                        self.agent_write(session, id, path, content);
                    } else {
                        self.agent_reply(
                            session,
                            id,
                            Reply::Error(format!("guru could not read {path}")),
                        );
                    }
                }
                Waiting::Restore {
                    session,
                    turn,
                    location,
                } => {
                    if read {
                        self.agent_restore_file(session, turn, &location);
                    } else {
                        self.agent_note(
                            session,
                            format!("could not read {} to restore it", location.path),
                        );
                    }
                }
            }
        }
    }

    // ---------------------------------------------------------------------------------------
    // Saves.
    // ---------------------------------------------------------------------------------------

    /// Starts the next save of the agent queue, if no write is under way.
    pub(super) fn next_agent_save(&mut self) {
        while self.agents.edits.saving.is_none() && !self.writing() {
            let Some(save) = self.agents.edits.saves.pop_front() else {
                return;
            };
            let buffer = save.buffer;
            if !self.buffers.contains_key(buffer) {
                self.agent_save_finished(save, Err("the buffer is gone".to_string()));
                continue;
            }
            // The user's own changes, saved before a prompt, are formatted as `:w` formats
            // them; an agent's file is written as the agent wrote it (review M8 M-5).
            let then = match save.purpose {
                SavePurpose::CleanStart { .. } => AfterWrite::AgentUser,
                _ => AfterWrite::Agent,
            };
            self.agents.edits.saving = Some(save);
            self.write_buffer(&WriteSpec {
                buffer,
                force: false,
                file: None,
                lines: None,
                then,
                rename: false,
                encoding: None,
            });
            if !self.is_writing(buffer) && !self.formatting_before_write(buffer) {
                // Refused at once; the message says why.
                let reason = self.message.as_ref().map_or_else(
                    || "guru could not write the file".to_string(),
                    |m| m.text().to_string(),
                );
                if let Some(save) = self.agents.edits.saving.take() {
                    self.agent_save_finished(save, Err(reason));
                }
            }
        }
    }

    /// A save of the agent queue ended.
    pub(super) fn agent_save_done(&mut self, buffer: BufferId, result: Result<(), String>) {
        let Some(save) = self.agents.edits.saving.take_if(|s| s.buffer == buffer) else {
            return;
        };
        self.agent_save_finished(save, result);
        self.next_agent_save();
    }

    fn agent_save_finished(&mut self, save: Save, result: Result<(), String>) {
        let buffer = save.buffer;
        self.agent_mirrors_saved(buffer, &result);
        // A failed save leaves the agent's changes in the buffer, still the agent's: another
        // write of the agent's, or rejecting the turn, does not take them for the user's
        // (review M8 H-4).
        let agents_unsaved =
            result.is_err() && !matches!(save.purpose, SavePurpose::CleanStart { .. });
        if !agents_unsaved && !self.agents.edits.saves.iter().any(|s| s.buffer == buffer) {
            self.agents.edits.agent_changed.remove(&buffer);
        }
        match save.purpose {
            SavePurpose::Write { session, id } => {
                let reply = match result {
                    Ok(()) => Reply::Written,
                    Err(error) => Reply::Error(error),
                };
                self.agent_reply(session, id, reply);
            }
            SavePurpose::Restore {
                session,
                turn,
                location,
            } => match result {
                Ok(()) => {
                    self.agent_forget_file(session, turn, &location);
                    self.agent_note(session, format!("restored {}", location.path));
                }
                Err(error) => self.agent_note(
                    session,
                    format!(
                        "could not restore {}: {error}; :Agent reject {turn} tries again",
                        location.path
                    ),
                ),
            },
            SavePurpose::CleanStart { session } => {
                let ready = match self.agents.edits.clean_starts.get_mut(&session) {
                    Some(start) => {
                        start.remaining.remove(&buffer);
                        start.failed |= result.is_err();
                        start.remaining.is_empty()
                    }
                    None => false,
                };
                if ready && let Some(start) = self.agents.edits.clean_starts.remove(&session) {
                    if start.failed {
                        self.error("guru: not sent: a buffer could not be written");
                    } else {
                        self.agent_send_now(session);
                    }
                }
            }
        }
        if let Some(id) = self.agents.shown {
            self.agent_header(id);
        }
        // Writes of other sessions that waited for this save go on.
        self.agent_unblock(buffer);
    }

    /// "Save and send": saves the buffers with unsaved changes, then sends the prompt.
    pub(super) fn agent_save_then_send(&mut self, session: SessionId, buffers: Vec<BufferId>) {
        let buffers: Vec<BufferId> = buffers
            .into_iter()
            .filter(|b| self.buffers.get(*b).is_some_and(|b| b.is_modified()))
            .collect();
        if buffers.is_empty() {
            self.agent_send_now(session);
            return;
        }
        self.agents.edits.clean_starts.insert(
            session,
            CleanStart {
                remaining: buffers.iter().copied().collect(),
                failed: false,
            },
        );
        for buffer in buffers {
            self.agents.edits.saves.push_back(Save {
                buffer,
                purpose: SavePurpose::CleanStart { session },
            });
        }
        self.next_agent_save();
    }

    // ---------------------------------------------------------------------------------------
    // Review, accept, reject.
    // ---------------------------------------------------------------------------------------

    /// The turn `turn` names, or else the last turn with changes to review.
    fn agent_turn_record(&self, session: SessionId, turn: Option<u64>) -> Option<TurnRecord> {
        let s = self.agents.session(session)?;
        match turn {
            Some(turn) => s.turns.iter().find(|t| t.turn == turn && t.is_open()),
            None => s.turns.iter().rev().find(|t| t.is_open()),
        }
        .cloned()
    }

    /// `:Agent review [turn]`, `gr`: opens a tab page for each file the turn changed,
    /// comparing it in diff mode with its content from before the turn.
    pub(super) fn agent_review(&mut self, session: SessionId, turn: Option<u64>) {
        let Some(record) = self.agent_turn_record(session, turn) else {
            self.info("guru: no changes of the agent's to review");
            return;
        };
        let Some(root) = self.agents.session(session).map(|s| s.root.clone()) else {
            return;
        };
        // A review starts from a window of a file, not the pane, the file tree, or a list,
        // whose options its tab pages would copy (review M8 M-4).
        let editing = |editor: &Self, buffer: BufferId| {
            editor
                .buffers
                .get(buffer)
                .is_some_and(|b| matches!(b.kind(), BufferKind::File | BufferKind::Scratch))
        };
        if !editing(self, self.window.buffer())
            && let Some(other) = self.window_ids().into_iter().find(|&id| {
                self.window_by_id(id)
                    .is_some_and(|w| editing(self, w.buffer()))
            })
        {
            self.enter_window(other);
        }
        let Some(agent) = self
            .agents
            .session(session)
            .map(|s| make_visible(&s.config.name).into_owned())
        else {
            return;
        };
        for file in &record.files {
            // Named after the session and the turn, so that two sessions' turns of the same
            // number differ (plan more-agents §6.5); a second review goes to the open one.
            let name = format!(
                "[before {agent} #{session} turn {}] {}",
                record.turn,
                make_visible(&relative(&root, &file.location.path))
            );
            let key = (session, record.turn, file.location.clone());
            if let Some(index) = self.agent_review_tab(&key) {
                self.goto_tab(index);
                continue;
            }
            let buffer = match self.agent_buffer_of(&file.location) {
                Some(buffer) => buffer,
                None => self.add_buffer(Some(file.location.clone()), None),
            };
            self.new_tab(self.tab_index + 1);
            self.tab.agent_shown = Some(session);
            self.show_buffer(buffer, Leave::Hide, ReturnColumn::LineStart);
            let before = file.before.as_deref().unwrap_or_default();
            let before = before.strip_suffix('\n').unwrap_or(before);
            if let Some(base) = self.open_diff_base(&name, Text::from(before)) {
                let buffers = &self.buffers;
                self.agents
                    .edits
                    .reviews
                    .retain(|b, _| buffers.get(*b).is_some());
                self.agents.edits.reviews.insert(base, key);
            }
        }
        self.info(format!(
            "guru: turn {}: {} file(s); :Agent accept {} or :Agent reject {}",
            record.turn,
            record.files.len(),
            record.turn,
            record.turn
        ));
    }

    /// The tab page that shows the review buffer of `key`, a session, a turn, and a file, if
    /// one does. Names cannot tell: two paths can be shown alike (review more-agents L-4).
    fn agent_review_tab(&self, key: &(SessionId, u64, Location)) -> Option<usize> {
        let shows = |buffer: BufferId| {
            self.agents.edits.reviews.get(&buffer) == Some(key)
                && self.buffers.get(buffer).is_some()
        };
        let here = self
            .window_ids()
            .into_iter()
            .any(|w| self.window_by_id(w).is_some_and(|w| shows(w.buffer())));
        if here {
            return Some(self.tab_index);
        }
        // The other tab pages, in order, without the current one.
        self.other_tabs
            .iter()
            .position(|tab| tab.windows.values().any(|w| shows(w.buffer())))
            .map(|i| if i < self.tab_index { i } else { i + 1 })
    }

    /// `:Agent accept [turn]`: keeps the turn's changes (every turn's, without a number).
    pub(super) fn agent_accept(&mut self, session: SessionId, turn: Option<u64>) {
        let Some(s) = self.agents.session_mut(session) else {
            return;
        };
        let before = s.turns.len();
        let mut accepted = Vec::new();
        s.turns.retain(|t| {
            let keep = turn.is_some_and(|n| n != t.turn) || !t.is_open();
            if !keep {
                accepted.push(t.turn);
            }
            keep
        });
        if before == s.turns.len() || accepted.is_empty() {
            self.info("guru: no changes of the agent's to accept");
            return;
        }
        let list: Vec<String> = accepted.iter().map(u64::to_string).collect();
        self.agent_note(session, format!("you accepted turn {}", list.join(", ")));
        self.info(format!("guru: accepted turn {}", list.join(", ")));
    }

    /// `:Agent reject [turn]`: puts each file the turn changed back as it was before the
    /// turn, and deletes the files it created.
    pub(super) fn agent_reject(&mut self, session: SessionId, turn: Option<u64>) {
        let Some(record) = self.agent_turn_record(session, turn) else {
            self.info("guru: no changes of the agent's to reject");
            return;
        };
        let running = self
            .agents
            .session(session)
            .is_some_and(|s| s.turn == Some(record.turn));
        if running {
            self.error("guru: the turn is still running; :Agent cancel stops it");
            return;
        }
        self.agent_note(session, format!("rejecting turn {}", record.turn));
        for file in &record.files {
            self.agent_restore_file(session, record.turn, &file.location);
        }
    }

    /// Restores one file of a rejected turn, asking first if it changed after the agent
    /// wrote it.
    fn agent_restore_file(&mut self, session: SessionId, turn: u64, location: &Location) {
        let Some(file) = self.agent_file_record(session, turn, location) else {
            return;
        };
        let buffer = self.agent_buffer_of(location);
        let state = buffer
            .and_then(|b| self.buffers.get(b))
            .map(|b| b.load_state());
        // Unsaved changes in the file's local buffer are the user's, made after the turn
        // (plan agent-protection §5.10), or another session's.
        let mirror_changed = self.agent_changed_mirror(location, session).is_some();
        let ask = |editor: &mut Self| {
            editor.agents.questions.push_back(Question::RestoreChanged {
                session,
                turn,
                path: location.path.clone(),
            });
        };
        match (buffer, state) {
            (None, _) if file.before.is_none() && mirror_changed => ask(self),
            (None, _) if file.before.is_none() => self.agent_restore_now(session, turn, location),
            (None, _) => {
                let buffer = self.add_buffer(Some(location.clone()), None);
                self.agent_wait_for_read(buffer, session, turn, location);
            }
            (Some(buffer), Some(LoadState::NotLoaded | LoadState::Loading { .. })) => {
                self.agent_wait_for_read(buffer, session, turn, location);
            }
            (Some(_), Some(LoadState::Loaded | LoadState::New)) => {
                let current = self.buffer_content(location);
                // A restore that could not be saved left the text from before the turn in
                // the buffer: it is saved again.
                let as_left = current.as_deref() == Some(file.written.as_str())
                    && !self.buffers_modified_at(location, session);
                let restored = current.is_some() && current == file.before;
                if (as_left || restored) && !mirror_changed {
                    self.agent_restore_now(session, turn, location);
                } else {
                    ask(self);
                }
            }
            _ => self.agent_note(
                session,
                format!("could not read {} to restore it", location.path),
            ),
        }
    }

    /// Whether the buffer of `location` has changes that are not `session`'s.
    fn buffers_modified_at(&self, location: &Location, session: SessionId) -> bool {
        self.agent_buffer_of(location).is_some_and(|b| {
            self.agent_owner(b) != Some(session)
                && self.buffers.get(b).is_some_and(|buf| buf.is_modified())
        })
    }

    fn agent_wait_for_read(
        &mut self,
        buffer: BufferId,
        session: SessionId,
        turn: u64,
        location: &Location,
    ) {
        if let Some(effect) = self.start_load(buffer) {
            self.effects.push(effect);
        }
        self.agents.edits.waiting.push((
            buffer,
            Waiting::Restore {
                session,
                turn,
                location: location.clone(),
            },
        ));
    }

    fn agent_file_record(
        &self,
        session: SessionId,
        turn: u64,
        location: &Location,
    ) -> Option<FileRecord> {
        self.agents
            .session(session)?
            .turns
            .iter()
            .find(|t| t.turn == turn)?
            .files
            .iter()
            .find(|f| f.location == *location)
            .cloned()
    }

    /// Forgets a file of a turn, and the turn once it has none.
    fn agent_forget_file(&mut self, session: SessionId, turn: u64, location: &Location) {
        if let Some(s) = self.agents.session_mut(session) {
            for record in s.turns.iter_mut().filter(|t| t.turn == turn) {
                record.files.retain(|f| f.location != *location);
            }
            s.turns.retain(TurnRecord::is_open);
        }
    }

    /// The user answered whether to restore a file that changed after the agent wrote it.
    pub(super) fn agent_restore_answered(
        &mut self,
        session: SessionId,
        turn: u64,
        path: &EnvPath,
        restore: bool,
    ) {
        let Some(env) = self
            .agents
            .session(session)
            .map(|s| s.env.as_env_id().clone())
        else {
            return;
        };
        let location = Location::new(env, path.clone());
        if restore {
            self.agent_restore_now(session, turn, &location);
        } else {
            self.agent_forget_file(session, turn, &location);
            self.agent_note(session, format!("kept {path} as it is"));
        }
    }

    /// Puts a file back as it was before the turn, or deletes it if the turn created it. If
    /// another session's save of the file runs or waits, the restore waits for it to end
    /// (review more-agents M-1).
    fn agent_restore_now(&mut self, session: SessionId, turn: u64, location: &Location) {
        let Some(file) = self.agent_file_record(session, turn, location) else {
            return;
        };
        if let Some(buffer) = self.agent_buffer_of(location)
            && self.agent_other_save_pending(buffer, session)
        {
            self.agents.edits.blocked.push((
                buffer,
                Waiting::Restore {
                    session,
                    turn,
                    location: location.clone(),
                },
            ));
            return;
        }
        let Some(before) = file.before else {
            let unsaved = self
                .agent_buffer_of(location)
                .filter(|&b| self.buffers.get(b).map(|b| b.load_state()) == Some(LoadState::New));
            if let Some(buffer) = unsaved {
                // Its save failed: the file was never made, and only its buffers go.
                self.remove_buffer(buffer, Removal::Delete, true);
                self.agents.edits.agent_changed.remove(&buffer);
                self.agent_remove_mirror(location);
                self.agent_forget_file(session, turn, location);
                self.agent_note(
                    session,
                    format!("dropped {}, which turn {turn} did not save", location.path),
                );
                return;
            }
            self.agents
                .edits
                .removing
                .push((session, turn, location.clone()));
            self.effects
                .push(Effect::TreeOperation(TreeOperation::Remove {
                    location: location.clone(),
                    directory: false,
                }));
            return;
        };
        let Some(buffer) = self.agent_buffer_of(location) else {
            return;
        };
        match self.set_buffer_content(buffer, &before) {
            Err(error) => self.agent_note(
                session,
                format!("could not restore {}: {error}", location.path),
            ),
            Ok(changed) => {
                let modified = self.buffers.get(buffer).is_some_and(|b| b.is_modified());
                let restored = self.buffer_content(location).unwrap_or(before);
                self.agent_follow_mirror(buffer, location, &restored, session);
                if !changed && !modified {
                    self.agent_mirrors_saved(buffer, &Ok(()));
                    self.agent_forget_file(session, turn, location);
                    self.agent_note(session, format!("{} is as it was", location.path));
                    return;
                }
                self.agent_mark_changed(buffer, session);
                self.agents.edits.saves.push_back(Save {
                    buffer,
                    purpose: SavePurpose::Restore {
                        session,
                        turn,
                        location: location.clone(),
                    },
                });
                self.next_agent_save();
            }
        }
    }

    /// A file operation ended: the deletion of a file a rejected turn created, perhaps.
    pub(super) fn agent_tree_operation_done(
        &mut self,
        operation: &TreeOperation,
        result: &Result<(), String>,
    ) {
        let TreeOperation::Remove { location, .. } = operation else {
            return;
        };
        let Some(index) = self
            .agents
            .edits
            .removing
            .iter()
            .position(|(_, _, l)| l == location)
        else {
            return;
        };
        let (session, turn, location) = self.agents.edits.removing.remove(index);
        match result {
            Ok(()) => {
                // The user chose to delete it: its buffer goes too, with changes made after
                // the agent's, which would otherwise keep guru from quitting (review M8 M-4).
                if let Some(buffer) = self.agent_buffer_of(&location) {
                    self.remove_buffer(buffer, Removal::Delete, true);
                    self.agents.edits.agent_changed.remove(&buffer);
                }
                self.agent_remove_mirror(&location);
                self.agent_forget_file(session, turn, &location);
                self.agent_note(
                    session,
                    format!("deleted {}, which turn {turn} created", location.path),
                );
            }
            Err(error) => self.agent_note(
                session,
                format!(
                    "could not delete {}: {error}; :Agent reject {turn} tries again",
                    location.path
                ),
            ),
        }
    }

    /// Forgets the writes of a session whose agent is gone that wait for their files to be
    /// read. Writes already in buffers are still saved: the user allowed them.
    pub(super) fn agent_edits_dropped(&mut self, session: SessionId) {
        for list in [
            &mut self.agents.edits.waiting,
            &mut self.agents.edits.blocked,
        ] {
            list.retain(|(_, w)| match w {
                Waiting::Write { session: s, .. } => *s != session,
                Waiting::Restore { .. } => true,
            });
        }
        // Its prompt is not sent once the buffers are saved.
        self.agents.edits.clean_starts.remove(&session);
    }

    /// The agent took back a request: a write of it that waits for its file is forgotten.
    pub(super) fn agent_request_gone(&mut self, session: SessionId, id: &RequestId) {
        for list in [
            &mut self.agents.edits.waiting,
            &mut self.agents.edits.blocked,
        ] {
            list.retain(|(_, w)| {
                !matches!(w, Waiting::Write { session: s, id: i, .. } if *s == session && i == id)
            });
        }
    }
}
