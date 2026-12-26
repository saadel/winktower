use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{Duration, Utc};
use tokio::sync::{broadcast, oneshot};
use uuid::Uuid;

use crate::devices::Devices;
use crate::model::*;
use crate::policy::PolicyEngine;

/// Sessions untouched for this long are dropped from the board.
const SESSION_TTL_HOURS: i64 = 12;
/// Finished requests kept for the history view.
pub const HISTORY_LIMIT: usize = 200;

struct Pending {
    approval: Approval,
    reply: Option<oneshot::Sender<Decision>>,
    outcome: Option<Outcome>,
    answered_by: Option<DeviceRef>,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Session>,
    pending: HashMap<Uuid, Pending>,
    muted: HashSet<Agent>,
    /// Newest first.
    history: Arc<Vec<HistoryEntry>>,
}

/// Live state shared by the HTTP server and any UI.
pub struct Store {
    inner: Mutex<Inner>,
    rev: AtomicU64,
    tx: broadcast::Sender<TowerEvent>,
    /// Paired remote devices. In memory until [`Devices::load`].
    pub devices: Devices,
    /// Local auto-approve / guardrail policy engine (`rules.toml`, hot-reloaded).
    pub policy: Arc<PolicyEngine>,
}

impl Store {
    pub fn new() -> Arc<Self> {
        Self::with_policy(Arc::new(PolicyEngine::default()))
    }

    pub fn with_policy(policy: Arc<PolicyEngine>) -> Arc<Self> {
        let (tx, _) = broadcast::channel(256);
        Arc::new(Self {
            inner: Mutex::new(Inner::default()),
            rev: AtomicU64::new(0),
            tx,
            devices: Devices::default(),
            policy,
        })
    }

    pub fn rev(&self) -> u64 {
        self.rev.load(Ordering::Acquire)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<TowerEvent> {
        self.tx.subscribe()
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = self.inner.lock().unwrap();
        self.snapshot_of(&inner)
    }

    fn snapshot_of(&self, inner: &Inner) -> Snapshot {
        let mut sessions: Vec<_> = inner.sessions.values().cloned().collect();
        sessions.sort_by(|a, b| {
            a.state.priority().cmp(&b.state.priority()).then(b.updated_at.cmp(&a.updated_at))
        });
        let mut approvals: Vec<_> = inner.pending.values().map(|p| p.approval.clone()).collect();
        approvals.sort_by_key(|a| a.created_at);
        Snapshot {
            rev: self.rev(),
            sessions,
            approvals,
            history: inner.history.clone(),
            policy_mode: self.policy.mode(),
        }
    }

    /// Restore history saved by a previous run (newest first). Emits a change.
    pub fn seed_history(&self, entries: Vec<HistoryEntry>) {
        let mut inner = self.inner.lock().unwrap();
        inner.history = Arc::new(entries.into_iter().take(HISTORY_LIMIT).collect());
        self.emit_changed(&inner);
    }

    pub fn clear_history(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.history = Arc::default();
        self.emit_changed(&inner);
    }

    /// Cut a device off, including any event stream it has open.
    pub fn revoke_device(&self, id: Uuid) -> bool {
        let found = self.devices.revoke(id);
        if found {
            self.refresh();
        }
        found
    }

    /// Redraw UIs after something outside sessions and approvals changed (devices).
    pub fn refresh(&self) {
        self.emit_changed(&self.inner.lock().unwrap());
    }

    fn emit_changed(&self, inner: &Inner) {
        self.rev.fetch_add(1, Ordering::Release);
        let _ = self.tx.send(TowerEvent::Changed(self.snapshot_of(inner)));
    }

    /// Update session state from a hook event.
    pub fn apply(&self, ev: &HookEvent) {
        let mut inner = self.inner.lock().unwrap();
        let now = Utc::now();
        let key = ev.session_key();

        // The session moved on, so its open requests were answered in the agent itself (which
        // never cancels our hook). Hand them back and file them as withdrawn.
        let moved_on = |a: &Approval| match &ev.kind {
            HookKind::ToolEnd { tool } => &a.tool_name == tool,
            HookKind::Prompt | HookKind::Stop { .. } | HookKind::SessionEnd => true,
            _ => false,
        };
        for p in inner.pending.values_mut().filter(|p| p.approval.session_key == key && moved_on(&p.approval)) {
            p.outcome.get_or_insert(Outcome::Withdrawn);
            if let Some(reply) = p.reply.take() {
                let _ = reply.send(Decision::Ask);
            }
        }

        if matches!(ev.kind, HookKind::SessionEnd) {
            inner.sessions.remove(&key);
            self.emit_changed(&inner);
            return;
        }

        let has_pending = inner.pending.values().any(|p| p.approval.session_key == key);
        let s = inner.sessions.entry(key.clone()).or_insert_with(|| Session {
            key: key.clone(),
            agent: ev.agent,
            session_id: ev.session_id.clone(),
            cwd: ev.cwd.clone(),
            project: project_name(ev.cwd.as_deref()),
            state: SessionState::Working,
            last_tool: None,
            last_message: None,
            started_at: now,
            updated_at: now,
        });
        if ev.cwd.is_some() && s.cwd != ev.cwd {
            s.cwd = ev.cwd.clone();
            s.project = project_name(ev.cwd.as_deref());
        }
        s.updated_at = now;
        match &ev.kind {
            HookKind::SessionStart => s.state = SessionState::WaitingForInput,
            HookKind::Prompt => {
                s.state = SessionState::Working;
                s.last_message = None;
            }
            HookKind::ToolStart { tool } | HookKind::ToolEnd { tool } => {
                s.last_tool = Some(tool.clone());
                if !has_pending {
                    s.state = SessionState::Working;
                }
            }
            HookKind::PermissionRequest { tool, .. } => {
                s.last_tool = Some(tool.clone());
                s.state = SessionState::NeedsApproval;
            }
            HookKind::WaitingForInput => {
                if !has_pending {
                    s.state = SessionState::WaitingForInput;
                }
            }
            HookKind::Stop { message } => {
                s.state = SessionState::Done;
                s.last_message = message.as_deref().map(|m| m.trim().chars().take(MESSAGE_CHARS).collect()).filter(|m: &String| !m.is_empty());
            }
            HookKind::SessionEnd | HookKind::Other => {}
        }

        let finished = matches!(ev.kind, HookKind::Stop { .. }).then(|| s.clone());

        let cutoff = now - Duration::hours(SESSION_TTL_HOURS);
        inner.sessions.retain(|_, s| s.updated_at > cutoff);
        self.emit_changed(&inner);
        if let Some(s) = finished {
            let _ = self.tx.send(TowerEvent::Finished(s));
        }
    }

    /// Record a permission request resolved automatically by the policy engine.
    /// Does not queue a pending approval or emit [`TowerEvent::ApprovalRequested`],
    /// so neither the menu bar nor phones are interrupted.
    pub fn record_auto_decision(&self, ev: &HookEvent, outcome: Outcome, risk: Risk) {
        let HookKind::PermissionRequest { tool, summary, suggestions, .. } = &ev.kind else {
            return;
        };
        let now = Utc::now();
        let key = ev.session_key();
        let mut inner = self.inner.lock().unwrap();

        let has_pending = inner.pending.values().any(|p| p.approval.session_key == key);
        let s = inner.sessions.entry(key.clone()).or_insert_with(|| Session {
            key: key.clone(),
            agent: ev.agent,
            session_id: ev.session_id.clone(),
            cwd: ev.cwd.clone(),
            project: project_name(ev.cwd.as_deref()),
            state: SessionState::Working,
            last_tool: None,
            last_message: None,
            started_at: now,
            updated_at: now,
        });
        if ev.cwd.is_some() && s.cwd != ev.cwd {
            s.cwd = ev.cwd.clone();
            s.project = project_name(ev.cwd.as_deref());
        }
        s.last_tool = Some(tool.clone());
        s.updated_at = now;
        if !has_pending && s.state == SessionState::NeedsApproval {
            s.state = SessionState::Working;
        }

        let approval = Approval {
            id: Uuid::new_v4(),
            session_key: key,
            agent: ev.agent,
            project: project_name(ev.cwd.as_deref()),
            tool_name: tool.clone(),
            summary: visible(summary),
            tool_input: serde_json::Value::Null,
            created_at: now,
            suggestions: suggestions.clone(),
            always_label: None,
            risk,
        };
        let history = Arc::make_mut(&mut inner.history);
        history.insert(0, HistoryEntry {
            approval,
            outcome,
            closed_at: now,
            answered_by: None,
        });
        history.truncate(HISTORY_LIMIT);

        let cutoff = now - Duration::hours(SESSION_TTL_HOURS);
        inner.sessions.retain(|_, s| s.updated_at > cutoff);
        self.emit_changed(&inner);
    }

    /// Register a permission request and get a receiver for the decision.
    pub fn open_approval(&self, ev: &HookEvent) -> Option<(Uuid, oneshot::Receiver<Decision>)> {
        let HookKind::PermissionRequest { tool, input, summary, suggestions } = &ev.kind else {
            return None;
        };
        let (tx, rx) = oneshot::channel();
        let clean_summary = visible(summary);
        let risk = classify_risk(&clean_summary);
        let mut approval = Approval {
            always_label: None,
            id: Uuid::new_v4(),
            session_key: ev.session_key(),
            agent: ev.agent,
            project: project_name(ev.cwd.as_deref()),
            tool_name: tool.clone(),
            summary: clean_summary,
            tool_input: input.clone(),
            created_at: Utc::now(),
            suggestions: suggestions.clone(),
            risk,
        };
        // Approving a plan can't carry a standing rule as well.
        if approval.tool_label() == "plan" {
            approval.suggestions.clear();
        }
        approval.always_label = approval.always_label();
        let id = approval.id;
        let mut inner = self.inner.lock().unwrap();
        inner.pending.insert(id, Pending { approval: approval.clone(), reply: Some(tx), outcome: None, answered_by: None });
        // Changed first, so a UI reacting to the request already has it in its snapshot.
        self.emit_changed(&inner);
        let _ = self.tx.send(TowerEvent::ApprovalRequested(approval));
        Some((id, rx))
    }

    /// Answer a pending approval. Returns false if it's no longer pending, or if the answer
    /// doesn't fit (a question left open, answers to something that isn't a question).
    pub fn decide(&self, id: Uuid, decision: Decision) -> bool {
        self.decide_from(id, decision, None)
    }

    /// [`Store::decide`], noting the remote device that answered.
    pub fn decide_from(&self, id: Uuid, decision: Decision, by: Option<DeviceRef>) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let Some(p) = inner.pending.get_mut(&id) else { return false };
        let questions = p.approval.questions();
        let decision = match decision {
            Decision::Answer { answers, .. } => {
                let complete = questions.iter().all(|q| answers.get(&q.question).is_some_and(|a| !a.trim().is_empty()));
                if questions.is_empty() || !complete || answers.len() != questions.len() {
                    return false;
                }
                let mut input = p.approval.tool_input.clone();
                input["answers"] = serde_json::json!(answers);
                Decision::Answer { answers, input }
            }
            // A question can't be allowed, only answered: let the agent ask it.
            Decision::Allow | Decision::AllowAlways { .. } if !questions.is_empty() => Decision::Ask,
            // Claude ignores a bare "allow" for a plan; it wants the plan back.
            Decision::Allow | Decision::AllowAlways { .. } if p.approval.tool_label() == "plan" => {
                Decision::Answer { answers: Default::default(), input: p.approval.tool_input.clone() }
            }
            d => d,
        };
        let Some(tx) = p.reply.take() else { return false };
        // "Always allow" carries the rules the agent proposed for this request.
        let decision = match decision {
            Decision::AllowAlways { permissions } if permissions.is_empty() => {
                Decision::AllowAlways { permissions: p.approval.suggestions.clone() }
            }
            d => d,
        };
        let outcome = Outcome::of(&decision);
        let sent = tx.send(decision).is_ok();
        if sent {
            p.outcome = Some(outcome);
            p.answered_by = by;
        }
        sent
    }

    /// Enable or mute an agent's hooks. Muting also withdraws its pending approvals.
    pub fn set_agent_enabled(&self, agent: Agent, enabled: bool) {
        let mut inner = self.inner.lock().unwrap();
        if enabled {
            inner.muted.remove(&agent);
            return;
        }
        inner.muted.insert(agent);
        for p in inner.pending.values_mut().filter(|p| p.approval.agent == agent) {
            p.outcome.get_or_insert(Outcome::Withdrawn);
            if let Some(reply) = p.reply.take() {
                let _ = reply.send(Decision::Ask);
            }
        }
    }

    pub fn is_agent_enabled(&self, agent: Agent) -> bool {
        !self.inner.lock().unwrap().muted.contains(&agent)
    }

    /// Record that nobody answered in time (the server then hands it back to the agent).
    pub fn mark_timed_out(&self, id: Uuid) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(p) = inner.pending.get_mut(&id) {
            p.reply = None;
            p.outcome.get_or_insert(Outcome::TimedOut);
        }
    }

    /// Forget an approval (answered, timed out, or the agent hung up).
    pub fn close_approval(&self, id: Uuid) {
        let mut inner = self.inner.lock().unwrap();
        let Some(p) = inner.pending.remove(&id) else { return };
        let key = p.approval.session_key.clone();
        let mut approval = p.approval;
        approval.tool_input = serde_json::Value::Null;
        let history = Arc::make_mut(&mut inner.history);
        history.insert(0, HistoryEntry {
            approval,
            outcome: p.outcome.unwrap_or(Outcome::Withdrawn),
            closed_at: Utc::now(),
            answered_by: p.answered_by,
        });
        history.truncate(HISTORY_LIMIT);
        let still_pending = inner.pending.values().any(|p| p.approval.session_key == key);
        if let Some(s) = inner.sessions.get_mut(&key) {
            if !still_pending && s.state == SessionState::NeedsApproval {
                s.state = SessionState::Working;
            }
        }
        self.emit_changed(&inner);
    }
}

/// Closes the approval when dropped — including when the agent kills the hook
/// mid-wait (user pressed Esc, session ended) and axum drops the handler future.
pub struct ApprovalGuard {
    pub store: Arc<Store>,
    pub id: Uuid,
}

impl Drop for ApprovalGuard {
    fn drop(&mut self) {
        self.store.close_approval(self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: HookKind) -> HookEvent {
        HookEvent { agent: Agent::ClaudeCode, session_id: "s".into(), cwd: None, kind }
    }

    #[test]
    fn open_approval_escapes_bidi_and_control_chars_in_summary() {
        let store = Store::new();
        let ask = HookEvent {
            agent: Agent::OpenCode,
            session_id: "s".into(),
            cwd: None,
            kind: HookKind::PermissionRequest {
                tool: "shell".into(),
                input: serde_json::Value::Null,
                summary: "ls \u{202e}txt\rrm".into(),
                suggestions: Vec::new(),
            },
        };
        let (id, _rx) = store.open_approval(&ask).unwrap();
        let summary = &store.snapshot().approvals[0].summary;
        assert_eq!(summary, "ls \\u{202e}txt\\u{d}rm");
        store.close_approval(id);
    }

    #[test]
    fn answered_in_the_agent_withdraws_the_card() {
        let store = Store::new();
        let ask = ev(HookKind::PermissionRequest {
            tool: "Bash".into(), input: serde_json::Value::Null, summary: "ls".into(), suggestions: Vec::new(),
        });
        let (id, mut rx) = store.open_approval(&ask).unwrap();

        store.apply(&ev(HookKind::ToolEnd { tool: "Read".into() }));
        assert!(rx.try_recv().is_err(), "another tool finishing leaves it open");

        store.apply(&ev(HookKind::ToolEnd { tool: "Bash".into() }));
        assert_eq!(rx.try_recv().unwrap(), Decision::Ask);
        store.close_approval(id);
        assert_eq!(store.snapshot().history[0].outcome, Outcome::Withdrawn);
    }

    #[test]
    fn muting_an_agent_withdraws_only_its_pending_approvals() {
        let store = Store::new();
        let req = || HookKind::PermissionRequest {
            tool: "run_command".into(), input: serde_json::Value::Null, summary: "ls".into(), suggestions: Vec::new(),
        };
        let (agy_id, mut agy_rx) = store.open_approval(&HookEvent { agent: Agent::Antigravity, session_id: "a".into(), cwd: None, kind: req() }).unwrap();
        let (_claude_id, mut claude_rx) = store.open_approval(&HookEvent { agent: Agent::ClaudeCode, session_id: "c".into(), cwd: None, kind: req() }).unwrap();

        assert!(store.is_agent_enabled(Agent::Antigravity));
        store.set_agent_enabled(Agent::Antigravity, false);
        assert!(!store.is_agent_enabled(Agent::Antigravity));
        assert!(store.is_agent_enabled(Agent::ClaudeCode));
        assert_eq!(agy_rx.try_recv().unwrap(), Decision::Ask);
        assert!(claude_rx.try_recv().is_err());

        store.close_approval(agy_id);
        assert_eq!(store.snapshot().history[0].outcome, Outcome::Withdrawn);

        store.set_agent_enabled(Agent::Antigravity, true);
        assert!(store.is_agent_enabled(Agent::Antigravity));
    }
}
