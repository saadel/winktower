//! Local auto-approve / guardrail policy engine (`rules.toml`).
//!
//! Evaluates incoming permission requests before Winktower queues a blocking approval
//! or sends push notifications. Config is hot-reloaded whenever the file's mtime changes.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{classify_risk, Agent, Decision, Risk};

/// How unmatched requests are handled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolicyMode {
    /// Current default: ask the user on every unmatched request.
    #[default]
    Ask,
    /// Auto-approve `normal` risk requests; ask on `medium`/`high` risk or questions/plans.
    Guardrail,
    /// Only auto-approve requests matched by an explicit `allow` rule; ask otherwise.
    Strict,
}

impl PolicyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PolicyMode::Ask => "ask",
            PolicyMode::Guardrail => "guardrail",
            PolicyMode::Strict => "strict",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PolicyMode::Ask => "Ask",
            PolicyMode::Guardrail => "Guardrail",
            PolicyMode::Strict => "Strict",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ask" => Some(PolicyMode::Ask),
            "guardrail" => Some(PolicyMode::Guardrail),
            "strict" => Some(PolicyMode::Strict),
            _ => None,
        }
    }
}

/// Action taken when a `[[rule]]` matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleAction {
    Allow,
    Deny,
    Ask,
}

impl RuleAction {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleAction::Allow => "allow",
            RuleAction::Deny => "deny",
            RuleAction::Ask => "ask",
        }
    }
}

/// A single ordered `[[rule]]` entry in `rules.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub action: RuleAction,
    /// Optional agent slug or label filter (case-insensitive, e.g. `"claude"`).
    #[serde(default)]
    pub agent: Option<String>,
    /// Optional tool name glob (case-insensitive, e.g. `"Bash"`, `"Write*"`).
    #[serde(default)]
    pub tool: Option<String>,
    /// Optional command matcher: prefix match, or regex when prefixed with `"re:"`.
    #[serde(default)]
    pub cmd: Option<String>,
    /// Optional path glob match (e.g. `"**/.env*"`, `"~/.ssh/**"`).
    #[serde(default)]
    pub path: Option<String>,
    /// Optional reason sent back to the agent on auto-deny (and shown in dry-runs).
    #[serde(default)]
    pub reason: Option<String>,
}

/// Deserialized `rules.toml` document.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default)]
    pub mode: PolicyMode,
    #[serde(default, rename = "rule")]
    pub rules: Vec<Rule>,
}

/// Compiled form of [`Rule`] so regexes are built once on load/reload.
#[derive(Debug)]
struct CompiledRule {
    index: usize,
    raw: Rule,
    cmd_regex: Option<Regex>,
}

#[derive(Debug)]
struct CompiledPolicy {
    mode: PolicyMode,
    rules: Vec<CompiledRule>,
}

impl CompiledPolicy {
    fn from_policy(policy: &Policy) -> anyhow::Result<Self> {
        let mut rules = Vec::with_capacity(policy.rules.len());
        for (index, raw) in policy.rules.iter().cloned().enumerate() {
            let cmd_regex = match raw.cmd.as_deref() {
                Some(c) if c.starts_with("re:") => {
                    let pattern = &c[3..];
                    Some(Regex::new(pattern).map_err(|e| {
                        anyhow::anyhow!("rule #{}: invalid cmd regex {pattern:?}: {e}", index + 1)
                    })?)
                }
                _ => None,
            };
            rules.push(CompiledRule { index, raw, cmd_regex });
        }
        Ok(Self { mode: policy.mode, rules })
    }
}

/// Metadata about the rule that matched (1-indexed for human display).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchedRule {
    pub index: usize,
    pub action: RuleAction,
    pub reason: Option<String>,
    pub summary: String,
}

/// Result of evaluating a permission request against the active policy.
#[derive(Debug, Clone)]
pub struct PolicyVerdict {
    pub mode: PolicyMode,
    pub risk: Risk,
    pub decision: Decision,
    pub matched: Option<MatchedRule>,
    /// True when the policy resolved the request without prompting a human.
    pub auto: bool,
}

/// Default location for `rules.toml`: `~/.config/winktower/rules.toml` (respecting `XDG_CONFIG_HOME`).
pub fn default_policy_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("winktower").join("rules.toml");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(crate::data_dir);
    home.join(".config").join("winktower").join("rules.toml")
}

/// Resolves which `rules.toml` path to read: prefers [`default_policy_path`], falling back to
/// `<data_dir>/rules.toml` if that file already exists.
pub fn resolve_policy_path() -> PathBuf {
    let primary = default_policy_path();
    if primary.exists() {
        return primary;
    }
    let fallback = crate::data_dir().join("rules.toml");
    if fallback.exists() {
        return fallback;
    }
    primary
}

/// Starter `rules.toml` written by `towerd policy init`.
pub const STARTER_RULES_TOML: &str = r#"# Winktower Auto-Approve / Guardrail Policy
# Hot-reloaded automatically on save — no need to restart towerd.
#
# Modes:
#   "ask"       - Ask on every unmatched request (default when no file exists)
#   "guardrail" - Auto-approve normal risk; ask on medium/high risk or questions/plans
#   "strict"    - Only auto-approve explicit `allow` rules; ask otherwise
mode = "guardrail"

# Rules are evaluated top-to-bottom; the first matching rule wins.
# Supported fields per [[rule]]:
#   action = "allow" | "deny" | "ask"
#   agent  = "claude" | "codex" | "opencode" | "cursor" | "copilot" | "antigravity" | "hermes"
#   tool   = "Bash" | "Read" | "Write*"   (case-insensitive glob)
#   cmd    = "git status" | "re:^cargo (test|check)"  (prefix match, or "re:" regex)
#   path   = "**/.env*" | "~/.ssh/**"     (glob match; ~ expands to $HOME)
#   reason = "Message sent back to the agent on deny"

[[rule]]
action = "deny"
path = "**/.env*"
reason = "Blocked by Winktower policy: .env files are protected"

[[rule]]
action = "deny"
path = "~/.ssh/**"
reason = "Blocked by Winktower policy: SSH keys are protected"

[[rule]]
action = "deny"
cmd = "rm -rf /"
reason = "Blocked by Winktower policy: refusing destructive rm -rf /"

[[rule]]
action = "ask"
cmd = "re:^(sudo |git push (-f|--force)|DROP TABLE|drop table)"

[[rule]]
action = "allow"
tool = "Bash"
cmd = "re:^(cargo (test|check|clippy)|git (status|diff|log)|npm test|pnpm test)"
"#;

/// Update (or create) the top-level `mode = "..."` line in `rules.toml`, preserving existing rules.
pub fn set_mode_in_file(path: &Path, mode: PolicyMode) -> anyhow::Result<()> {
    if !path.exists() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = format!(
            "# Winktower Auto-Approve / Guardrail Policy\nmode = \"{}\"\n",
            mode.as_str()
        );
        fs::write(path, content)?;
        return Ok(());
    }
    let existing = fs::read_to_string(path)?;
    let mut replaced = false;
    let mut lines: Vec<String> = Vec::new();
    for line in existing.lines() {
        let trimmed = line.trim_start();
        if !replaced && trimmed.starts_with("mode") {
            let after = trimmed["mode".len()..].trim_start();
            if after.starts_with('=') {
                lines.push(format!("mode = \"{}\"", mode.as_str()));
                replaced = true;
                continue;
            }
        }
        lines.push(line.to_owned());
    }
    let mut updated = if replaced {
        lines.join("\n")
    } else {
        format!("mode = \"{}\"\n{existing}", mode.as_str())
    };
    if !updated.ends_with('\n') {
        updated.push('\n');
    }
    // Validate before writing.
    let parsed: Policy = toml::from_str(&updated)?;
    CompiledPolicy::from_policy(&parsed)?;
    fs::write(path, updated)?;
    Ok(())
}

/// Write the starter `rules.toml` to `path`. Refuses to overwrite unless `force` is true.
pub fn init_policy_file(path: &Path, force: bool) -> anyhow::Result<()> {
    if path.exists() && !force {
        anyhow::bail!("{} already exists (pass --force to overwrite)", path.display());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, STARTER_RULES_TOML)?;
    Ok(())
}

/// Parse a TOML policy string.
pub fn parse_policy(content: &str) -> anyhow::Result<Policy> {
    let policy: Policy = toml::from_str(content)?;
    let _ = CompiledPolicy::from_policy(&policy)?;
    Ok(policy)
}

/// Evaluate a request directly against an in-memory [`Policy`].
pub fn evaluate_policy(
    policy: &Policy,
    agent: Agent,
    tool_name: &str,
    summary: &str,
    input: &Value,
) -> PolicyVerdict {
    let compiled = CompiledPolicy::from_policy(policy).unwrap_or_else(|_| CompiledPolicy {
        mode: PolicyMode::Ask,
        rules: Vec::new(),
    });
    evaluate_compiled(&compiled, agent, tool_name, summary, input)
}

struct CachedPolicy {
    path: Option<PathBuf>,
    mtime: Option<SystemTime>,
    compiled: CompiledPolicy,
}

/// Thread-safe, mtime-cached policy engine shared by [`crate::Store`].
pub struct PolicyEngine {
    inner: Mutex<CachedPolicy>,
}

impl Default for PolicyEngine {
    fn default() -> Self {
        Self::from_path(resolve_policy_path())
    }
}

impl PolicyEngine {
    /// Load policy from `path` and hot-reload whenever its modification time changes.
    pub fn from_path(path: PathBuf) -> Self {
        let mtime = file_mtime(&path);
        let compiled = load_compiled(&path).unwrap_or_else(|e| {
            tracing::warn!(path = %path.display(), error = %e, "failed to load rules.toml; defaulting to ask mode");
            CompiledPolicy { mode: PolicyMode::Ask, rules: Vec::new() }
        });
        Self {
            inner: Mutex::new(CachedPolicy { path: Some(path), mtime, compiled }),
        }
    }

    /// Create an engine backed by a fixed in-memory [`Policy`] (for unit tests).
    pub fn with_policy(policy: Policy) -> Self {
        let compiled = CompiledPolicy::from_policy(&policy).expect("valid test policy");
        Self {
            inner: Mutex::new(CachedPolicy { path: None, mtime: None, compiled }),
        }
    }

    /// Return the active [`PolicyMode`], reloading `rules.toml` if its mtime changed.
    pub fn mode(&self) -> PolicyMode {
        let mut guard = self.inner.lock().unwrap();
        maybe_reload(&mut guard);
        guard.compiled.mode
    }

    /// Evaluate a permission request, reloading `rules.toml` first if its mtime changed.
    pub fn evaluate(
        &self,
        agent: Agent,
        tool_name: &str,
        summary: &str,
        input: &Value,
    ) -> PolicyVerdict {
        let mut guard = self.inner.lock().unwrap();
        maybe_reload(&mut guard);
        evaluate_compiled(&guard.compiled, agent, tool_name, summary, input)
    }

    /// Return the config file path if this engine is file-backed.
    pub fn path(&self) -> Option<PathBuf> {
        self.inner.lock().unwrap().path.clone()
    }
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn load_compiled(path: &Path) -> anyhow::Result<CompiledPolicy> {
    if !path.exists() {
        return Ok(CompiledPolicy { mode: PolicyMode::Ask, rules: Vec::new() });
    }
    let content = fs::read_to_string(path)?;
    let policy: Policy = toml::from_str(&content)?;
    CompiledPolicy::from_policy(&policy)
}

fn maybe_reload(cached: &mut CachedPolicy) {
    let Some(path) = cached.path.as_deref() else { return };
    let current = file_mtime(path);
    if current == cached.mtime {
        return;
    }
    match load_compiled(path) {
        Ok(compiled) => {
            tracing::info!(
                path = %path.display(),
                mode = compiled.mode.as_str(),
                rules = compiled.rules.len(),
                "reloaded policy rules"
            );
            cached.compiled = compiled;
            cached.mtime = current;
        }
        Err(e) => {
            tracing::warn!(
                path = %path.display(),
                error = %e,
                "failed to reload rules.toml; keeping previous policy"
            );
            cached.mtime = current;
        }
    }
}

fn is_interactive_tool(agent: Agent, tool_name: &str) -> bool {
    matches!((agent, tool_name), (Agent::ClaudeCode, "AskUserQuestion" | "ExitPlanMode"))
}

fn effective_risk(summary: &str, input: &Value) -> Risk {
    let mut risk = classify_risk(summary);
    if risk == Risk::High {
        return risk;
    }
    for candidate in extract_paths(summary, input) {
        let r = classify_risk(&candidate);
        if r == Risk::High {
            return Risk::High;
        }
        if r == Risk::Medium {
            risk = Risk::Medium;
        }
    }
    if let Some(cmd) = input.get("command").and_then(Value::as_str) {
        let r = classify_risk(cmd);
        if r == Risk::High {
            return Risk::High;
        }
        if r == Risk::Medium {
            risk = Risk::Medium;
        }
    }
    risk
}

fn evaluate_compiled(
    compiled: &CompiledPolicy,
    agent: Agent,
    tool_name: &str,
    summary: &str,
    input: &Value,
) -> PolicyVerdict {
    let risk = effective_risk(summary, input);
    let paths = extract_paths(summary, input);
    let cmd_text = input
        .get("command")
        .or_else(|| input.get("CommandLine"))
        .and_then(Value::as_str)
        .unwrap_or(summary);

    for rule in &compiled.rules {
        if rule_matches(rule, agent, tool_name, cmd_text, &paths) {
            let matched = MatchedRule {
                index: rule.index + 1,
                action: rule.raw.action,
                reason: rule.raw.reason.clone(),
                summary: format_rule_summary(&rule.raw),
            };
            let (decision, auto) = match rule.raw.action {
                RuleAction::Allow => (Decision::Allow, true),
                RuleAction::Deny => (Decision::Deny { message: rule.raw.reason.clone() }, true),
                RuleAction::Ask => (Decision::Ask, false),
            };
            return PolicyVerdict {
                mode: compiled.mode,
                risk,
                decision,
                matched: Some(matched),
                auto,
            };
        }
    }

    // No explicit rule matched: apply mode defaults.
    // Never auto-approve interactive questions/plans or medium/high risk requests.
    if compiled.mode == PolicyMode::Guardrail
        && risk == Risk::Normal
        && !is_interactive_tool(agent, tool_name)
    {
        return PolicyVerdict {
            mode: compiled.mode,
            risk,
            decision: Decision::Allow,
            matched: None,
            auto: true,
        };
    }

    PolicyVerdict {
        mode: compiled.mode,
        risk,
        decision: Decision::Ask,
        matched: None,
        auto: false,
    }
}

fn rule_matches(
    rule: &CompiledRule,
    agent: Agent,
    tool_name: &str,
    cmd_text: &str,
    paths: &[String],
) -> bool {
    if let Some(expected) = rule.raw.agent.as_deref() {
        let exp = expected.trim().to_ascii_lowercase();
        if exp != "*" && exp != agent.slug() && exp != agent.label().to_ascii_lowercase() {
            return false;
        }
    }
    if let Some(tool_pat) = rule.raw.tool.as_deref() {
        if !glob_match(&tool_pat.to_ascii_lowercase(), &tool_name.to_ascii_lowercase()) {
            return false;
        }
    }
    if let Some(cmd_pat) = rule.raw.cmd.as_deref() {
        let matched = if let Some(re) = &rule.cmd_regex {
            re.is_match(cmd_text)
        } else {
            cmd_text.starts_with(cmd_pat)
        };
        if !matched {
            return false;
        }
    }
    if let Some(path_pat) = rule.raw.path.as_deref() {
        let expanded_pat = expand_tilde(path_pat);
        let matched = paths.iter().any(|p| {
            let expanded_p = expand_tilde(p);
            glob_match(&expanded_pat, &expanded_p)
        });
        if !matched {
            return false;
        }
    }
    true
}

fn format_rule_summary(r: &Rule) -> String {
    let mut parts = Vec::new();
    if let Some(a) = &r.agent {
        parts.push(format!("agent={a}"));
    }
    if let Some(t) = &r.tool {
        parts.push(format!("tool={t}"));
    }
    if let Some(c) = &r.cmd {
        parts.push(format!("cmd={c}"));
    }
    if let Some(p) = &r.path {
        parts.push(format!("path={p}"));
    }
    if parts.is_empty() {
        "catch-all".into()
    } else {
        parts.join(" ")
    }
}

fn expand_tilde(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            let h = home.to_string_lossy();
            let h = h.trim_end_matches('/');
            return format!("{h}/{rest}");
        }
    } else if s == "~" {
        if let Some(home) = std::env::var_os("HOME") {
            return home.to_string_lossy().into_owned();
        }
    }
    s.to_owned()
}

/// Extract candidate file paths from structured `tool_input` fields and shell tokens.
fn extract_paths(summary: &str, input: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(obj) = input.as_object() {
        for key in ["file_path", "filePath", "path", "target_file", "targetFile", "directory", "cwd"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                if !s.is_empty() {
                    out.push(s.to_owned());
                }
            }
        }
        if let Some(cmd) = obj.get("command").or_else(|| obj.get("CommandLine")).and_then(Value::as_str) {
            push_command_path_tokens(cmd, &mut out);
        }
    }
    push_command_path_tokens(summary, &mut out);
    out
}

fn push_command_path_tokens(text: &str, out: &mut Vec<String>) {
    for tok in text.split_whitespace() {
        let cleaned = tok.trim_matches(|c| matches!(c, '\'' | '"' | ';' | ',' | ')' | '(' | '>' | '<'));
        if cleaned.is_empty() || cleaned.starts_with('-') {
            continue;
        }
        if cleaned.contains('/') || cleaned.starts_with('.') || cleaned.starts_with('~') {
            out.push(cleaned.to_owned());
        }
    }
}

/// Lightweight glob matcher supporting `*`, `**`, and `?`.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_chars(&p, &t)
}

fn glob_match_chars(pattern: &[char], text: &[char]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;
    let mut star_double = false;

    while ti < text.len() {
        if pi < pattern.len() && pattern[pi] == '*' {
            let is_double = pi + 1 < pattern.len() && pattern[pi + 1] == '*';
            if is_double {
                pi += 2;
                // Collapse `**/` so `**/.env*` matches both `.env` and `dir/.env`.
                if pi < pattern.len() && pattern[pi] == '/' {
                    pi += 1;
                }
                star_pi = Some(pi);
                star_ti = ti;
                star_double = true;
            } else {
                pi += 1;
                star_pi = Some(pi);
                star_ti = ti;
                star_double = false;
            }
        } else if pi < pattern.len() && (pattern[pi] == '?' && text[ti] != '/' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if let Some(sp) = star_pi {
            if !star_double && text[star_ti] == '/' {
                return false;
            }
            star_ti += 1;
            ti = star_ti;
            pi = sp;
        } else {
            return false;
        }
    }

    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rule_precedence_first_match_wins() {
        let p = parse_policy(
            r#"
            mode = "guardrail"
            [[rule]]
            action = "deny"
            tool = "Bash"
            cmd = "rm -rf"
            reason = "no rm -rf"

            [[rule]]
            action = "allow"
            tool = "Bash"
            cmd = "rm -rf ./tmp"
            "#,
        )
        .unwrap();
        let v = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "rm -rf ./tmp", &json!({"command": "rm -rf ./tmp"}));
        assert_eq!(v.decision, Decision::Deny { message: Some("no rm -rf".into()) });
        assert_eq!(v.matched.unwrap().index, 1);
        assert!(v.auto);
    }

    #[test]
    fn guardrail_mode_allows_normal_and_asks_medium_and_high() {
        let p = parse_policy(r#"mode = "guardrail""#).unwrap();

        let safe = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "cargo test --workspace", &json!({"command": "cargo test --workspace"}));
        assert_eq!(safe.decision, Decision::Allow);
        assert_eq!(safe.risk, Risk::Normal);
        assert!(safe.auto);

        let med = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "npm install zod", &json!({"command": "npm install zod"}));
        assert_eq!(med.decision, Decision::Ask);
        assert_eq!(med.risk, Risk::Medium);
        assert!(!med.auto);

        let high = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "rm -rf ./build", &json!({"command": "rm -rf ./build"}));
        assert_eq!(high.decision, Decision::Ask);
        assert_eq!(high.risk, Risk::High);
        assert!(!high.auto);

        let env_read = evaluate_policy(&p, Agent::ClaudeCode, "Read", "/app/.env.local", &json!({"file_path": "/app/.env.local"}));
        assert_eq!(env_read.decision, Decision::Ask);
        assert_eq!(env_read.risk, Risk::High);
        assert!(!env_read.auto);

        let ssh_read = evaluate_policy(&p, Agent::ClaudeCode, "Read", "~/.ssh/id_ed25519", &json!({"file_path": "~/.ssh/id_ed25519"}));
        assert_eq!(ssh_read.decision, Decision::Ask);
        assert_eq!(ssh_read.risk, Risk::High);
        assert!(!ssh_read.auto);
    }

    #[test]
    fn guardrail_never_auto_approves_questions_or_plans() {
        let p = parse_policy(r#"mode = "guardrail""#).unwrap();
        let q = evaluate_policy(&p, Agent::ClaudeCode, "AskUserQuestion", "Which color?", &json!({"questions": []}));
        assert_eq!(q.decision, Decision::Ask);
        assert!(!q.auto);

        let plan = evaluate_policy(&p, Agent::ClaudeCode, "ExitPlanMode", "Plan", &json!({"plan": "do it"}));
        assert_eq!(plan.decision, Decision::Ask);
        assert!(!plan.auto);
    }

    #[test]
    fn strict_mode_only_allows_explicit_rules() {
        let p = parse_policy(
            r#"
            mode = "strict"
            [[rule]]
            action = "allow"
            cmd = "git status"
            "#,
        )
        .unwrap();

        let allowed = evaluate_policy(&p, Agent::Codex, "shell", "git status -s", &json!({"command": "git status -s"}));
        assert_eq!(allowed.decision, Decision::Allow);
        assert!(allowed.auto);

        let unmatched = evaluate_policy(&p, Agent::Codex, "shell", "cargo test", &json!({"command": "cargo test"}));
        assert_eq!(unmatched.decision, Decision::Ask);
        assert!(!unmatched.auto);
    }

    #[test]
    fn ask_mode_asks_unless_explicitly_matched() {
        let p = parse_policy(r#"mode = "ask""#).unwrap();
        let v = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "ls", &json!({"command": "ls"}));
        assert_eq!(v.decision, Decision::Ask);
        assert!(!v.auto);
    }

    #[test]
    fn agent_tool_regex_and_path_globs() {
        let p = parse_policy(
            r#"
            mode = "ask"
            [[rule]]
            action = "deny"
            path = "**/.env*"
            reason = "no env"

            [[rule]]
            action = "deny"
            path = "~/.ssh/**"
            reason = "no ssh"

            [[rule]]
            action = "allow"
            agent = "claude"
            tool = "Bash"
            cmd = "re:^cargo (test|check)"
            "#,
        )
        .unwrap();

        let env_cmd = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "cat .env", &json!({"command": "cat .env"}));
        assert_eq!(env_cmd.decision, Decision::Deny { message: Some("no env".into()) });

        let env_file = evaluate_policy(&p, Agent::Cursor, "Read", "read file", &json!({"file_path": "/repo/sub/.env.production"}));
        assert_eq!(env_file.decision, Decision::Deny { message: Some("no env".into()) });

        let ssh_cmd = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "cat ~/.ssh/config", &json!({"command": "cat ~/.ssh/config"}));
        assert_eq!(ssh_cmd.decision, Decision::Deny { message: Some("no ssh".into()) });

        let claude_ok = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "cargo check --all", &json!({"command": "cargo check --all"}));
        assert_eq!(claude_ok.decision, Decision::Allow);

        let codex_no = evaluate_policy(&p, Agent::Codex, "Bash", "cargo check --all", &json!({"command": "cargo check --all"}));
        assert_eq!(codex_no.decision, Decision::Ask);
    }

    #[test]
    fn high_risk_can_be_explicitly_overridden_by_allow_rule() {
        let p = parse_policy(
            r#"
            mode = "guardrail"
            [[rule]]
            action = "allow"
            tool = "Bash"
            cmd = "rm -rf ./target/tmp"
            "#,
        )
        .unwrap();
        let v = evaluate_policy(&p, Agent::ClaudeCode, "Bash", "rm -rf ./target/tmp", &json!({"command": "rm -rf ./target/tmp"}));
        assert_eq!(v.risk, Risk::High);
        assert_eq!(v.decision, Decision::Allow);
        assert!(v.auto);
        assert_eq!(v.matched.unwrap().index, 1);
    }

    #[test]
    fn starter_policy_parses_and_protects_high_risk() {
        let p = parse_policy(STARTER_RULES_TOML).unwrap();
        assert_eq!(p.mode, PolicyMode::Guardrail);
        assert_eq!(
            evaluate_policy(&p, Agent::ClaudeCode, "Bash", "cargo test --workspace", &json!({"command": "cargo test --workspace"})).decision,
            Decision::Allow
        );
        assert!(matches!(
            evaluate_policy(&p, Agent::ClaudeCode, "Bash", "cat .env", &json!({"command": "cat .env"})).decision,
            Decision::Deny { .. }
        ));
        assert!(matches!(
            evaluate_policy(&p, Agent::ClaudeCode, "Bash", "sudo ls", &json!({"command": "sudo ls"})).decision,
            Decision::Ask
        ));
        assert!(matches!(
            evaluate_policy(&p, Agent::ClaudeCode, "Bash", "git push --force origin main", &json!({"command": "git push --force origin main"})).decision,
            Decision::Ask
        ));
        assert!(matches!(
            evaluate_policy(&p, Agent::ClaudeCode, "Bash", "DROP TABLE users;", &json!({"command": "DROP TABLE users;"})).decision,
            Decision::Ask
        ));
    }

    #[test]
    fn glob_matcher_basics() {
        assert!(glob_match("**/.env*", ".env"));
        assert!(glob_match("**/.env*", ".env.local"));
        assert!(glob_match("**/.env*", "/a/b/c/.env.production"));
        assert!(!glob_match("**/.env*", "/a/b/env.txt"));
        assert!(glob_match("/Users/me/.ssh/**", "/Users/me/.ssh/id_ed25519"));
        assert!(glob_match("/Users/me/.ssh/**", "/Users/me/.ssh/keys/work"));
        assert!(glob_match("write*", "write_file"));
        assert!(!glob_match("a/*/c", "a/b/d/c"));
        assert!(glob_match("a/**/c", "a/b/d/c"));
    }

    #[test]
    fn hot_reloads_on_mtime_change() {
        let dir = std::env::temp_dir().join(format!("wt-policy-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rules.toml");
        fs::write(&path, "mode = \"ask\"\n").unwrap();

        let engine = PolicyEngine::from_path(path.clone());
        assert_eq!(engine.mode(), PolicyMode::Ask);

        // Sleep briefly so filesystem mtime advances reliably.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&path, "mode = \"guardrail\"\n").unwrap();
        // Bump mtime explicitly in case the filesystem has coarse (1s) resolution.
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now() + std::time::Duration::from_secs(2));
        }

        assert_eq!(engine.mode(), PolicyMode::Guardrail);
        let _ = fs::remove_dir_all(&dir);
    }
}
