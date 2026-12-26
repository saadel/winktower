//! The Settings window: a native secondary window sharing [`Bar`], with a toolbar of pages
//! (General, Requests, Agents, Devices, Shortcuts, About) over a right-aligned form.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::tok::{Family, TextStyle, type_};
use rune::{Color, Cx, El, Icon, LoginItemStatus, SharedWindowSpec, Shortcut, ShortcutError, col, el, icon, row, spacer, text};
use rune_kit::{Kit, SegmentedControl, ShortcutRecorder, ShortcutRecorderState, Switch, shortcut_error_message};
use tower_core::{Agent, install, tailnet::{self, Tailnet}};

use crate::settings::{self, Appearance, OnRequest};
use crate::ui::{Palette, ago};
use crate::{Bar, icons, panel};

pub const WINDOW_W: f32 = 600.0;
const LABEL_W: f32 = 190.0;
const BODY: TextStyle = type_::BODY;
const HERO: TextStyle = TextStyle::new(26.0, 500.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    General,
    Requests,
    Agents,
    Devices,
    Shortcuts,
    About,
}

impl Page {
    const ALL: [Page; 6] = [Page::General, Page::Requests, Page::Agents, Page::Devices, Page::Shortcuts, Page::About];

    fn label(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Requests => "Requests",
            Page::Agents => "Agents",
            Page::Devices => "Devices",
            Page::Shortcuts => "Shortcuts",
            Page::About => "About",
        }
    }

    fn icon(self) -> &'static Icon {
        match self {
            Page::General => &icons::GEAR,
            Page::Requests => &icons::BELL,
            Page::Agents => &icons::AGENTS,
            Page::Devices => &icons::PHONE,
            Page::Shortcuts => &icons::KEYBOARD,
            Page::About => &icons::INFO,
        }
    }
}

/// What the Agents page shows for one agent's user-wide hook config.
#[derive(Debug, Clone)]
pub struct AgentHook {
    pub agent: Agent,
    pub path: Option<PathBuf>,
    pub installed: bool,
    /// Connected, but Codex skips our hooks until they're trusted there.
    pub untrusted: bool,
    pub error: Option<String>,
}

/// Settings-window state kept in [`Bar`].
#[derive(Default)]
pub struct Prefs {
    pub page: Page,
    pub window: Option<rune::WindowHandle>,
    pub agents: Vec<AgentHook>,
    /// The Agents page lists every agent, not just the first few.
    pub all_agents: bool,
    pub login: Option<LoginItemStatus>,
    pub tailnet: Tailnet,
    /// Detected direct LAN HTTPS endpoint (e.g. `https://192.168.1.42:47822`).
    pub lan_url: Option<String>,
    /// SHA-256 hex fingerprint of the host's self-signed TLS cert.
    pub cert_fp: Option<String>,
    /// Display name included in the QR URI.
    pub host_name: String,
    /// Current ephemeral QR pairing token (in memory only, shown while active).
    pub pair_tok: Option<String>,
    /// Whether the QR code targets the native iOS app or a zero-install mobile browser.
    pub pair_mode: PairMode,
    /// How the last "Turn on" went, when the user has to do something about it.
    sharing: Sharing,
    /// What "Copy" last copied, so the button can say so.
    pub copied: Option<String>,
    /// The open-panel chord recorder on the Shortcuts page.
    pub hotkey: ShortcutRecorderState,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum PairMode {
    #[default]
    App,
    Browser,
}

#[derive(Default, PartialEq)]
enum Sharing {
    #[default]
    Idle,
    Working,
    /// Tailscale wants the user to allow it on this page first.
    Allow(String),
    Failed(String),
}

static OPEN: AtomicBool = AtomicBool::new(false);
/// Asking Tailscale now; its CLI can take seconds.
static ASKING: AtomicBool = AtomicBool::new(false);
/// How often the open window looks for a finished setup step.
#[allow(dead_code)]
const POLL: std::time::Duration = std::time::Duration::from_secs(2);

pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// Open the Settings window (or bring it forward) and close the dropdown.
pub fn open(s: &mut Bar) {
    if let Some(me) = &s.me
        && panel::is_open()
    {
        panel::close(me);
    }
    refresh(s);
    if let Some(w) = &s.prefs.window
        && !w.is_closed()
    {
        w.show();
        w.focus();
        return;
    }
    s.prefs.all_agents = false;
    let Some(me) = &s.me else { return };
    let spec = SharedWindowSpec::new("settings", "Winktower Settings", (WINDOW_W, 420.0), view)
        .min_size((WINDOW_W, 300.0))
        .fit_content_height()
        .centered()
        .on_key(on_key)
        .on_close(|s, _| {
            s.prefs.window = None;
            s.confirm_clear = false;
            OPEN.store(false, Ordering::Relaxed);
        });
    let w = me.open_shared_window(spec);
    w.focus();
    s.prefs.window = Some(w);
    if !OPEN.swap(true, Ordering::Relaxed) {
        watch(me.clone());
    }
}

/// Re-read things that can change outside the app: hook files and the login item.
fn refresh(s: &mut Bar) {
    s.prefs.login = Some(rune::login_item_status());
    s.prefs.copied = None;
    refresh_agents(s);
    check_tailnet(s);
}

/// Setup steps are finished elsewhere (in Codex, in Tailscale), so notice by ourselves.
fn watch(me: rune::AppHandle<Bar>) {
    std::thread::spawn(move || {
        while is_open() {
            std::thread::sleep(std::time::Duration::from_secs(1));
            me.update(|s, _| match s.prefs.page {
                Page::Agents if s.prefs.agents.iter().any(|h| h.untrusted) => refresh_agents(s),
                Page::Devices => {
                    if s.prefs.tailnet.broken() && s.prefs.pair_tok.is_none() {
                        // Only poll Tailscale every ~2s if no active QR session is ticking.
                        static TICK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                        if TICK.fetch_add(1, Ordering::Relaxed) % 2 == 0 {
                            check_tailnet(s);
                        }
                    }
                }
                _ => {}
            });
        }
    });
}

/// Ask Tailscale off the UI thread.
pub fn check_tailnet(s: &Bar) {
    if let Some(me) = s.me.clone()
        && !ASKING.swap(true, Ordering::Relaxed)
    {
        std::thread::spawn(move || {
            let found = tailnet::check();
            ASKING.store(false, Ordering::Relaxed);
            me.update(move |s, _| {
                if found != Tailnet::Unshared {
                    s.prefs.sharing = Sharing::Idle;
                }
                s.prefs.tailnet = found;
                s.refit();
            });
        });
    }
}

fn share(s: &mut Bar) {
    let Some(me) = s.me.clone() else { return };
    s.prefs.sharing = Sharing::Working;
    std::thread::spawn(move || {
        let result = tailnet::share();
        me.update(move |s, _| {
            s.prefs.sharing = match result {
                Ok(None) => Sharing::Idle,
                Ok(Some(url)) => Sharing::Allow(url),
                Err(e) => Sharing::Failed(e),
            };
            check_tailnet(s);
        });
    });
}

/// A paired phone that can't get through, as far as we know.
pub fn phone_cut_off(s: &Bar) -> bool {
    s.prefs.lan_url.is_none() && s.prefs.tailnet.broken() && s.store.devices.list().iter().any(|d| !d.revoked)
}

pub fn refresh_agents(s: &mut Bar) {
    let before = std::mem::take(&mut s.prefs.agents);
    s.prefs.agents = CONNECTABLE.iter().map(|&agent| {
        let path = config_path(agent);
        let installed = path.as_deref().is_some_and(|p| is_connected(agent, p));
        s.store.set_agent_enabled(agent, installed);
        let error = before.iter().find(|h| h.agent == agent).and_then(|h| h.error.clone());
        AgentHook { agent, installed, untrusted: installed && untrusted(agent, path.as_deref()), path, error }
    }).collect();
}

fn untrusted(agent: Agent, path: Option<&std::path::Path>) -> bool {
    agent == Agent::Codex && path.is_some_and(|p| !install::codex_trusts(p, &marker(agent)))
}

/// When we last heard from an agent, this run or in history.
fn heard(s: &Bar, agent: Agent) -> Option<chrono::DateTime<chrono::Utc>> {
    let live = s.snap.sessions.iter().filter(|x| x.agent == agent).map(|x| x.updated_at);
    live.chain(s.snap.history.iter().filter(|h| h.approval.agent == agent).map(|h| h.closed_at)).max()
}

/// Open a page or an app with macOS's `open`.
pub fn launch(args: &[&str]) {
    let _ = std::process::Command::new("/usr/bin/open").args(args).spawn().map(|mut c| c.wait());
}

const CODEX_APP: &str = "/Applications/ChatGPT.app";

/// Agents shown before "Show more". Connected ones always show.
const AGENTS_SHOWN: usize = 3;

/// Agents offered in Settings, the most common first. Adapters never tried with the real agent stay off.
const CONNECTABLE: [Agent; 5] = [Agent::ClaudeCode, Agent::Codex, Agent::OpenCode, Agent::Antigravity, Agent::Hermes];

/// The user-wide file Connect writes: settings we merge into, or a file that is wholly ours.
fn config_path(agent: Agent) -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    match agent {
        Agent::OpenCode => install::opencode_plugin_path(),
        Agent::Copilot => install::copilot_hook_path(),
        Agent::Codex => install::codex_hook_path(),
        Agent::Cursor => home().map(|h| h.join(".cursor/hooks.json")),
        Agent::Antigravity => home().map(|h| h.join(".gemini/config/hooks.json")),
        Agent::Hermes => install::hermes_plugin_dir(),
        _ => home().map(|h| h.join(".claude/settings.json")),
    }
}

fn marker(agent: Agent) -> String {
    install::marker(tower_core::DEFAULT_ADDR, agent.slug())
}

fn is_connected(agent: Agent, path: &std::path::Path) -> bool {
    match agent {
        Agent::OpenCode | Agent::Copilot => path.exists(),
        Agent::Hermes => path.join("__init__.py").exists(),
        _ => install::is_installed(path, &marker(agent)),
    }
}

fn set_connected(s: &mut Bar, agent: Agent, on: bool) {
    let Some(hook) = s.prefs.agents.iter_mut().find(|h| h.agent == agent) else { return };
    let Some(path) = hook.path.clone() else { return };
    let result = match (agent, on) {
        (Agent::OpenCode, on) => install::set_file(&path, install::OPENCODE_PLUGIN, on),
        (Agent::Copilot, on) => install::set_file(&path, &install::copilot_hook_file(tower_core::DEFAULT_ADDR), on),
        (Agent::Hermes, on) => install::set_hermes_plugin(&path, tower_core::DEFAULT_ADDR, on),
        (Agent::Antigravity, on) => {
            let hooks = on.then(|| install::antigravity_hooks(tower_core::DEFAULT_ADDR));
            install::set_entry(&path, "agent-tower", hooks.as_ref())
        }
        (Agent::Codex, true) => install::install(&path, &install::codex_hooks(tower_core::DEFAULT_ADDR), &marker(agent)),
        (Agent::Cursor, true) => install::install(&path, &install::cursor_hooks(tower_core::DEFAULT_ADDR), &marker(agent)),
        (_, true) => install::install(&path, &install::claude_hooks(tower_core::DEFAULT_ADDR), &marker(agent)),
        (_, false) => install::uninstall(&path, &marker(agent)),
    };
    hook.error = result.err().map(|e| format!("{e:#}"));
    hook.installed = is_connected(agent, &path);
    s.store.set_agent_enabled(agent, hook.installed);
    hook.untrusted = hook.installed && untrusted(agent, Some(&path));
    s.prefs.all_agents = true; // disconnecting mustn't make the row vanish
}

/// Swap the open-panel chord for `next` (None: no chord) and save it. On error the old one stays.
pub fn set_hotkey(s: &mut Bar, next: Option<&Shortcut>) -> Result<(), ShortcutError> {
    let me = s.me.as_ref().ok_or(ShortcutError::NotRunning)?;
    let new = next.map(|k| me.register_shortcut(k.clone(), |s, _| s.toggle_panel())).transpose()?;
    if let Some(old) = s.hotkey
        && let Err(e) = me.unregister_shortcut(old)
    {
        if let Some(new) = new {
            me.unregister_shortcut(new)?;
        }
        return Err(e);
    }
    s.hotkey = new;
    let chord = next.map(|k| k.to_string()).unwrap_or_default();
    settings::update(|st| st.hotkey = chord.into());
    Ok(())
}

fn on_key(s: &mut Bar, ev: &rune::KeyEvent, tx: &mut rune::Tx) -> bool {
    if ev.is_command('q') {
        tx.quit();
        return true;
    }
    if ev.is_command('w') || ev.key == rune::Key::Escape {
        tx.close_window();
        return true;
    }
    for (page, c) in Page::ALL.into_iter().zip(['1', '2', '3', '4', '5', '6']) {
        if ev.is_command(c) {
            s.prefs.page = page;
            return true;
        }
    }
    false
}

/// Headless scene: render a settings page through the main window.
pub fn scene(s: &mut Bar, page: Page, dark: bool) {
    s.scene_prefs = true;
    s.prefs.page = page;
    s.dark_override = Some(dark);
    s.snap = crate::ui::demo(false);
    s.prefs.login = Some(LoginItemStatus::Disabled);
    if page == Page::Devices {
        demo_devices(s);
    }
    s.prefs.agents = vec![
        AgentHook { agent: Agent::ClaudeCode, path: Some("~/.claude/settings.json".into()), installed: true, untrusted: false, error: None },
        AgentHook { agent: Agent::Codex, path: Some("~/.codex/hooks.json".into()), installed: false, untrusted: false, error: None },
        AgentHook { agent: Agent::OpenCode, path: Some("~/.config/opencode/plugins/agent-tower.js".into()), installed: true, untrusted: false, error: None },
        AgentHook { agent: Agent::Antigravity, path: Some("~/.gemini/config/hooks.json".into()), installed: false, untrusted: false, error: None },
        AgentHook { agent: Agent::Hermes, path: Some("~/.hermes/plugins/agent-tower".into()), installed: false, untrusted: false, error: None },
    ];
}

/// Headless scene: Codex connected but not trusted yet, and nothing heard from anyone.
pub fn scene_untrusted(s: &mut Bar, panel: bool) {
    scene(s, Page::Agents, true);
    s.scene_prefs = !panel;
    s.snap = Default::default();
    (s.prefs.agents[1].installed, s.prefs.agents[1].untrusted) = (true, true);
}

/// Headless scene: one step of getting a phone through.
pub fn scene_tailnet(s: &mut Bar, tailnet: Tailnet) {
    scene(s, Page::Devices, true);
    s.prefs.tailnet = tailnet;
}

/// A paired phone and a pending QR pairing session, in memory only.
fn demo_devices(s: &mut Bar) {
    s.prefs.host_name = "My Mac".into();
    s.prefs.lan_url = Some("https://192.168.1.42:47822".into());
    s.prefs.cert_fp = Some("a1b2c3d4e5f60718293a4b5c6d7e8f90123456789abcdef0123456789abcdef0".into());
    s.prefs.tailnet = Tailnet::Ready { url: "https://my-mac.tail1234.ts.net".into() };
    let code = s.store.devices.start_pairing("").code;
    s.store.devices.pair(&code, "iPhone");
    let (tok, _) = s.store.devices.start_ephemeral("");
    s.prefs.pair_tok = Some(tok);
}

pub fn view(s: &Bar, cx: &mut Cx<Bar>) -> El {
    let p = Palette::of(s, cx);
    let k = Kit::neutral(p.dark);
    cx.foreground(p.text);
    let page = match s.prefs.page {
        Page::General => general(s, &p, &k),
        Page::Requests => requests(&p, &k),
        Page::Agents => agents(s, &p),
        Page::Devices => devices(s, &p),
        Page::Shortcuts => shortcuts(s, &p, &k),
        Page::About => about(&p),
    };
    col().key("prefs").w(WINDOW_W).fill(p.bg)
        // The window's close, minimize and zoom buttons get their own strip above the tabs.
        .child(el().w_full().h(if cx.titlebar_inset() > 0.0 { 24.0 } else { 0.0 }))
        .child(toolbar(s, &p))
        .child(divider(&p))
        .child(col().key(format!("page-{:?}", s.prefs.page)).w_full().px(32.0).pt(22.0).pb(26.0).gap(16.0).child(page))
}

fn toolbar(s: &Bar, p: &Palette) -> El {
    let mut bar = row().key("toolbar").w_full().pt(10.0).pb(8.0).gap(4.0).center();
    for page in Page::ALL {
        let on = s.prefs.page == page;
        let color = if on { p.blue } else { p.dim };
        bar = bar.child(
            col().key(format!("page-tab-{}", page.label())).role("tab").label(page.label()).focusable(true)
                .w(84.0).h(56.0).radius(8.0).center().gap(4.0)
                .fill(if on { p.hover } else { Color::TRANSPARENT })
                .hover_fill(p.hover)
                .child(icon(page.icon(), 22.0).color(color))
                .child(text(page.label()).font(type_::LABEL).color(color))
                .on_press(move |s: &mut Bar| s.prefs.page = page),
        );
    }
    bar
}

// ---------------------------------------------------------------------------------------------
// Form pieces

fn divider(p: &Palette) -> El {
    el().w_full().h(1.0).fill(p.border)
}

/// A labelled row: the label right-aligned in a fixed column, controls to its right.
fn field(label: &str, p: &Palette, control: El) -> El {
    row().w_full().gap(14.0)
        .child(row().w(LABEL_W).h(24.0).center_y()
            .child(spacer())
            .child(text(format!("{label}:")).font(BODY).color(p.text)))
        .child(col().grow(1.0).gap(6.0).child(control))
}

fn hint(s: impl Into<String>, p: &Palette) -> El {
    text(s.into()).font(type_::LABEL).color(p.dim).w_full().wrap()
}

pub fn button(key: &str, label: &str, p: &Palette) -> El {
    el().key(key.to_string()).role("button").label(label).focusable(true)
        .h(26.0).px(12.0).radius(6.0).center()
        .fill(p.button).hover_fill(p.press)
        .child(text(label.to_string()).font(BODY).color(p.text))
}

/// A switch with its label in normal text, on the left edge of the column.
fn switch(label: &str, on: bool, enabled: bool, p: &Palette, k: &Kit, f: impl Fn(&mut Bar) + 'static) -> El {
    row().h(24.0).gap(10.0).center_y()
        .child(Switch::new(on).label(label).hide_label().disabled(!enabled).on_toggle(f).build(k))
        .child(text(label.to_string()).font(BODY).color(if enabled { p.text } else { p.dim }))
}

/// Copies `what`; says so until something else is copied.
fn copy_button(s: &Bar, key: &str, label: &str, what: String, p: &Palette) -> El {
    let done = s.prefs.copied.as_ref() == Some(&what);
    button(key, if done { "Copied" } else { label }, p).w(76.0).on_press(move |s: &mut Bar| {
        copy(&what);
        s.prefs.copied = Some(what.clone());
    })
}

// ---------------------------------------------------------------------------------------------
// Pages

fn general(s: &Bar, p: &Palette, k: &Kit) -> El {
    let cfg = settings::get();

    let login = match s.prefs.login {
        Some(LoginItemStatus::Enabled) => (true, true, None),
        Some(LoginItemStatus::Disabled) => (false, true, None),
        Some(LoginItemStatus::RequiresApproval) => {
            (false, true, Some("Waiting for approval in System Settings → General → Login Items."))
        }
        _ => (false, false, Some("Move Winktower to your Applications folder to use this.")),
    };
    let mut login_col = col().gap(6.0).child(
        switch("Launch at login", login.0, login.1, p, k, |s| {
            let on = s.prefs.login == Some(LoginItemStatus::Enabled);
            s.prefs.login = Some(rune::set_login_item(!on).unwrap_or_else(|_| rune::login_item_status()));
        }),
    );
    if let Some(h) = login.2 {
        login_col = login_col.child(hint(h, p));
    }

    let appearance = SegmentedControl::new(&Appearance::ALL.map(Appearance::label), Appearance::ALL.iter().position(|a| *a == cfg.appearance))
        .label("Appearance")
        .on_pick(|s: &mut Bar, i, _| {
            settings::update(|c| c.appearance = Appearance::ALL[i]);
            s.refit();
        })
        .build(k);

    let n = s.snap.history.len();
    let history = col().gap(8.0)
        .child(switch("Keep answered requests", cfg.keep_history, true, p, k, |s| {
            settings::update(|c| c.keep_history = !c.keep_history);
            if settings::get().keep_history {
                settings::save_history(&s.snap.history);
            }
        }))
        .child(hint(format!("{n} kept, {} at most. Stored only on this Mac.", tower_core::store::HISTORY_LIMIT), p))
        .child(row().child(if n == 0 { el() } else {
            button("clear-history-prefs", if s.confirm_clear { "Clear all history?" } else { "Clear history" }, p).on_press(|s: &mut Bar| s.clear_history())
        }));

    col().w_full().gap(16.0)
        .child(field("Startup", p, login_col))
        .child(divider(p))
        .child(field("Appearance", p, row().child(appearance)))
        .child(divider(p))
        .child(field("History", p, history))
}

fn requests(p: &Palette, k: &Kit) -> El {
    let cfg = settings::get();
    let mut choices = col().w_full().gap(10.0);
    for choice in OnRequest::ALL {
        let on = cfg.on_request == choice;
        choices = choices.child(
            row().w_full().key(format!("on-request-{}", choice.label())).role("radio").label(choice.label()).focusable(true)
                .gap(10.0).radius(6.0)
                .child(el().size(16.0, 16.0).radius(8.0).mt(1.0)
                    .border(if on { 5.0 } else { 1.0 }, if on { p.blue } else { p.dim })
                    .fill(if on { Color::WHITE } else { Color::TRANSPARENT }))
                .child(col().grow(1.0).min_w(0.0).gap(2.0)
                    .child(text(choice.label()).font(BODY).color(p.text))
                    .child(hint(choice.help(), p)))
                .on_press(move |_: &mut Bar| settings::update(|c| c.on_request = choice)),
        );
    }

    let available = rune_notify::available();
    let asks = cfg.on_request != OnRequest::MenuBarOnly;
    let finishes = available || cfg.on_request == OnRequest::OpenPanel;
    let alerts = col().gap(6.0)
        .child(switch("Permission requests", asks && cfg.alerts.requests, asks, p, k, |_| settings::update(|c| c.alerts.requests = !c.alerts.requests)))
        .child(switch("Questions", asks && cfg.alerts.questions, asks, p, k, |_| settings::update(|c| c.alerts.questions = !c.alerts.questions)))
        .child(switch("Agent finished", finishes && cfg.alerts.finished, finishes, p, k, |_| settings::update(|c| c.alerts.finished = !c.alerts.finished)))
        .child(hint("Each phone has its own choices, in its app.", p));
    let mut sound = col().gap(6.0).child(
        switch("Play a sound", cfg.sound, available, p, k, |_| settings::update(|c| c.sound = !c.sound)),
    );
    if !available {
        sound = sound.child(hint("Move Winktower to your Applications folder to get notifications.", p));
    }

    col().w_full().gap(16.0)
        .child(field("When a request arrives", p, choices))
        .child(divider(p))
        .child(field("Alert me about", p, alerts))
        .child(divider(p))
        .child(field("Notifications", p, sound))
        .child(divider(p))
        .child(field("If nobody answers", p, col().gap(4.0)
            .child(text("Hand back to the agent after 10 minutes").font(BODY).color(p.text))
            .child(hint("The agent then asks in its own window, as if Winktower weren't there.", p))))
}

fn agents(s: &Bar, p: &Palette) -> El {
    let mut list = col().w_full().gap(10.0);
    let all = &s.prefs.agents;
    let mut room = AGENTS_SHOWN.saturating_sub(all.iter().filter(|h| h.installed).count());
    let first: Vec<_> = all.iter().filter(|h| {
        let fits = h.installed || room > 0;
        if !h.installed { room = room.saturating_sub(1) }
        fits
    }).collect();
    let more = all.len() - first.len();
    let shown = if s.prefs.all_agents { all.iter().collect() } else { first };
    for h in shown {
        let agent = h.agent;
        let heard = heard(s, agent);
        let (status, color) = match heard {
            _ if h.untrusted => ("One step left".to_string(), p.amber),
            Some(t) if h.installed => match ago(t).as_str() {
                "now" => ("Connected · active now".into(), p.green),
                t => (format!("Connected · last heard from {t} ago"), p.green),
            },
            None if h.installed => ("Connected".into(), p.green),
            _ if agent == Agent::Antigravity => ("Asks here about every command and edit (overrides Turbo)".into(), p.dim),
            _ => ("Not connected".into(), p.dim),
        };
        let action = if h.installed {
            button(&format!("{}-remove", agent.slug()), "Disconnect", p).fill(Color::TRANSPARENT).hover_fill(p.hover).on_press(move |s: &mut Bar| set_connected(s, agent, false))
        } else {
            button(&format!("{}-install", agent.slug()), "Connect", p).on_press(move |s: &mut Bar| set_connected(s, agent, true))
        };
        let mut card = col().w_full().px(14.0).py(12.0).gap(6.0).radius(10.0).fill(p.card).border(1.0, p.border)
            .child(row().w_full().gap(14.0).center_y()
                .child(icons::logo_el(agent, 24.0, p.text))
                .child(col().grow(1.0).min_w(0.0).gap(2.0)
                    .child(text(h.agent.label()).font(type_::TITLE).color(p.text))
                    .child(text(status).font(type_::LABEL).color(color).w_full().truncate_middle()))
                .child(action));
        // What to do next, until we've heard from it.
        if h.untrusted {
            let app = std::path::Path::new(CODEX_APP).exists();
            let how = if app { "In Codex, open Settings → Hooks. In the terminal, type /hooks." } else { "Type /hooks in Codex." };
            card = card.child(divider(p))
                .child(hint("Codex only runs hooks you trust, so it can't ask here yet.", p))
                .child(step(1, how, p))
                .child(step(2, &format!("Trust the hooks that mention {}. That's Winktower, on this Mac.", tower_core::DEFAULT_ADDR), p));
            card = if app {
                card.child(row().w_full().gap(10.0).pt(2.0).center_y()
                    .child(button("open-codex", "Open Codex", p).on_press(|_: &mut Bar| launch(&["codex://settings/hooks-settings"])))
                    .child(col().grow(1.0).min_w(0.0).child(hint("This turns green by itself.", p))))
            } else {
                card.child(hint("This turns green by itself.", p))
            };
        } else if h.installed && heard.is_none() {
            card = card.child(hint(format!("Start something in {} to try it. If it was already open, restart it first.", agent.label()), p));
        }
        if let Some(e) = &h.error {
            card = card.child(text(e.clone()).font(type_::LABEL).color(p.red).w_full().wrap());
        }
        list = list.child(card);
    }
    col().w_full().gap(14.0)
        .child(hint("Connect an agent once and it works in all your projects. When Winktower isn't running, agents ask as usual.", p))
        .child(list)
        .child(if more == 0 { el() } else {
            let label = if s.prefs.all_agents { "Show less".to_string() } else { format!("Show {more} more") };
            row().child(button("more-agents", &label, p).on_press(|s: &mut Bar| s.prefs.all_agents = !s.prefs.all_agents))
        })
}

#[allow(dead_code)]
fn pair_link(code: &str, url: &str) -> String {
    tower_core::pairing::legacy_pair_link(code, url)
}

/// A numbered instruction.
fn step(n: u8, what: &str, p: &Palette) -> El {
    row().w_full().gap(8.0)
        .child(text(format!("{n}.")).font(type_::LABEL).color(p.dim).w(14.0))
        .child(col().grow(1.0).min_w(0.0).child(text(what.to_string()).font(type_::LABEL).color(p.text).w_full().wrap()))
}

/// Black on white whatever the theme, with the blank edge scanners need.
fn qr(what: &str) -> El {
    const DOT: f32 = 3.0;
    let Ok(code) = qrcode::QrCode::with_error_correction_level(what, qrcode::EcLevel::L) else { return el() };
    let n = code.width();
    let dots = code.to_colors();
    let mut grid = col().key("pair-qr").role("image").label("Pairing code to scan").px(DOT * 4.0).py(DOT * 4.0).radius(8.0).fill(Color::WHITE);
    for line in dots.chunks(n) {
        let mut cells = row().h(DOT);
        for run in line.chunk_by(|a, b| a == b) {
            let fill = if run[0] == qrcode::Color::Dark { Color::BLACK } else { Color::TRANSPARENT };
            cells = cells.child(el().size(DOT * run.len() as f32, DOT).fill(fill));
        }
        grid = grid.child(cells);
    }
    grid
}

fn copy(text: &str) {
    use std::io::Write;
    let child = std::process::Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn();
    if let Ok(mut child) = child {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(text.as_bytes());
        }
        let _ = child.wait();
    }
}

fn transport_pill(label: &str, active: bool, p: &Palette) -> El {
    let dot = if active { p.green } else { p.dim };
    row().px(8.0).py(3.0).gap(6.0).radius(999.0).center_y()
        .fill(if active { p.hover } else { Color::TRANSPARENT })
        .border(1.0, p.border)
        .child(el().size(6.0, 6.0).radius(3.0).fill(dot))
        .child(text(label.to_string()).font(type_::LABEL).color(if active { p.text } else { p.dim }))
}

fn start_pair(s: &mut Bar) {
    let (tok, _) = s.store.devices.start_ephemeral("");
    s.prefs.pair_tok = Some(tok);
    s.prefs.copied = None;
    check_tailnet(s);
}

fn devices(s: &Bar, p: &Palette) -> El {
    let mut page = col().w_full().gap(14.0)
        .child(hint("Pair your iPhone in seconds over Local Wi-Fi (pinned TLS), or add Tailscale to reach this Mac away from home.", p));
    let card = || col().w_full().px(14.0).py(12.0).gap(8.0).radius(10.0).fill(p.card).border(1.0, p.border);
    let mono = |t: &str| col().grow(1.0).min_w(0.0)
        .child(text(t.to_string()).font(type_::LABEL.family(Family::Mono)).color(p.text).w_full().truncate_middle());

    let ts_url = match &s.prefs.tailnet {
        Tailnet::Ready { url } => Some(url.clone()),
        _ => None,
    };
    let lan_url = s.prefs.lan_url.clone();
    let has_transport = ts_url.is_some() || lan_url.is_some();

    // Transport status pills.
    page = page.child(
        row().gap(8.0).center_y()
            .child(transport_pill(
                if lan_url.is_some() { "Local Wi-Fi" } else { "Local Wi-Fi unavailable" },
                lan_url.is_some(),
                p,
            ))
            .child(transport_pill(
                match &s.prefs.tailnet {
                    Tailnet::Ready { .. } => "Tailscale",
                    Tailnet::Checking => "Tailscale…",
                    _ => "Tailscale off",
                },
                ts_url.is_some(),
                p,
            ))
    );

    // Always warn loudly if Funnel puts the daemon on the public internet.
    if matches!(s.prefs.tailnet, Tailnet::Public) {
        let cmd = "tailscale funnel --https=443 off".to_string();
        page = page.child(card()
            .child(text("Winktower is open to the internet").font(type_::TITLE).color(p.red))
            .child(hint("Tailscale Funnel is on, so anyone can reach it. Turn this off now, in Terminal:", p))
            .child(row().w_full().gap(10.0).center_y().child(mono(&cmd)).child(copy_button(s, "copy-funnel", "Copy", cmd, p))));
    }

    // Active QR pairing card (works on Local Wi-Fi even without Tailscale!).
    if has_transport {
        let eph = s.store.devices.ephemeral();
        if let Some(session) = &eph {
            if session.used {
                let who = session.redeemed_by.as_ref().map(|d| d.name.as_str()).unwrap_or("iPhone");
                page = page.child(card()
                    .child(row().w_full().gap(12.0).center_y()
                        .child(el().size(10.0, 10.0).radius(5.0).fill(p.green))
                        .child(col().grow(1.0).min_w(0.0).gap(2.0)
                            .child(text("Paired!").font(type_::TITLE).color(p.green))
                            .child(hint(format!("{who} is now connected to this Mac."), p)))
                        .child(button("pair-another", "Pair another", p).on_press(start_pair))));
            } else if chrono::Utc::now() < session.expires_at {
                if let Some(tok) = &s.prefs.pair_tok {
                    let host = if s.prefs.host_name.is_empty() {
                        tower_core::pairing::host_display_name()
                    } else {
                        s.prefs.host_name.clone()
                    };
                    let mode = s.prefs.pair_mode;
                    let link = match mode {
                        PairMode::App => tower_core::pairing::PairUri::new(
                            host.clone(),
                            ts_url.clone(),
                            lan_url.clone(),
                            tok.clone(),
                            s.prefs.cert_fp.clone(),
                        )
                        .encode(),
                        PairMode::Browser => {
                            let base = ts_url.as_deref().or(lan_url.as_deref()).unwrap_or("https://127.0.0.1");
                            let enc_name: String = host
                                .bytes()
                                .map(|b| match b {
                                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                                        (b as char).to_string()
                                    }
                                    _ => format!("%{b:02X}"),
                                })
                                .collect();
                            format!("{}/pair?tok={}&name={}", base.trim_end_matches('/'), tok, enc_name)
                        }
                    };
                    let seg = |key: &'static str, label: &'static str, target: PairMode| {
                        let active = mode == target;
                        el().key(key.to_string())
                            .role("button")
                            .label(label)
                            .h(26.0)
                            .px(12.0)
                            .radius(6.0)
                            .fill(if active { p.button } else { rune::Color::TRANSPARENT })
                            .hover_fill(if active { p.button } else { p.hover })
                            .center()
                            .child(text(label).font(type_::LABEL).color(if active { p.text } else { p.dim }))
                            .on_press(move |s: &mut Bar| s.prefs.pair_mode = target)
                    };
                    let toggle = row()
                        .gap(2.0)
                        .px(3.0)
                        .py(3.0)
                        .radius(9.0)
                        .fill(p.bg)
                        .border(1.0, p.border)
                        .child(seg("pair-mode-app", "iOS App", PairMode::App))
                        .child(seg("pair-mode-browser", "Browser", PairMode::Browser));
                    let secs = (session.expires_at - chrono::Utc::now()).num_seconds().max(0);
                    let timer = format!("{:02}:{:02}", secs / 60, secs % 60);
                    let (title, s1, s2) = match mode {
                        PairMode::App => (
                            "Pair iPhone",
                            "Scan this code with your iPhone Camera.",
                            "Tap the Winktower banner to connect.",
                        ),
                        PairMode::Browser => (
                            "Pair browser",
                            "Scan with your phone camera (iOS or Android).",
                            "Accept the certificate warning, then tap Connect.",
                        ),
                    };
                    page = page.child(card()
                        .child(row().w_full().center_y().child(toggle))
                        .child(row().w_full().gap(18.0).center_y()
                            .child(qr(&link))
                            .child(col().grow(1.0).min_w(0.0).gap(8.0)
                                .child(text(title).font(type_::TITLE).color(p.text))
                                .child(step(1, s1, p))
                                .child(step(2, s2, p))
                                .child(hint(format!("Single-use link · expires in {timer}"), p))
                                .child(row().gap(8.0)
                                    .child(button("pair-regenerate", "Regenerate", p).on_press(start_pair))
                                    .child(copy_button(s, "copy-link", "Copy link", link, p).w(96.0))))));
                }
            } else {
                page = page.child(card()
                    .child(text("Pairing link expired").font(type_::TITLE).color(p.text))
                    .child(hint("Generate a fresh single-use QR code to pair your iPhone.", p))
                    .child(row().child(button("pair-device", "Regenerate", p).on_press(start_pair))));
            }
        } else {
            page = page.child(row().child(button("pair-device", "Pair iPhone", p).on_press(start_pair)));
        }
    }

    // Optional away-from-home Tailscale setup card (non-blocking when LAN is active).
    let todo = |title: &str, why: &str| card()
        .child(text(title.to_string()).font(type_::TITLE).color(p.text))
        .child(hint(why, p));
    let go = |key: &str, label: &str, args: &'static [&'static str]| row().child(button(key, label, p).on_press(move |_: &mut Bar| launch(args)));
    page = match &s.prefs.tailnet {
        Tailnet::Ready { .. } | Tailnet::Public | Tailnet::Checking => page,
        Tailnet::Missing => page.child(todo("Away from home? Add Tailscale", "Local Wi-Fi works right away. Install Tailscale on this Mac and your iPhone to answer requests over cellular.")
            .child(go("get-tailscale", "Get Tailscale", &["https://tailscale.com/download"]))),
        Tailnet::Off => page.child(todo("Tailscale is off", "Local Wi-Fi still works. Open Tailscale to enable away-from-home access.")
            .child(go("open-tailscale", "Open Tailscale", &["-a", "Tailscale"]))),
        Tailnet::SignedOut => page.child(todo("Sign in to Tailscale", "Use the same account here and on your phone for away-from-home access.")
            .child(go("open-tailscale", "Open Tailscale", &["-a", "Tailscale"]))),
        Tailnet::Taken => page.child(todo("Tailscale is sharing something else", "Another app already uses your Tailscale address. Run `tailscale serve status` in Terminal to inspect.")),
        Tailnet::Unshared => {
            let c = todo("Enable away-from-home access", "Share Winktower over your private Tailscale network.");
            page.child(match &s.prefs.sharing {
                Sharing::Working => c.child(hint("Turning on…", p)),
                Sharing::Allow(url) => {
                    let url = url.clone();
                    c.child(hint("Tailscale wants you to allow this once in your browser, then press Turn on again.", p))
                        .child(row().gap(8.0)
                            .child(button("allow-serve", "Allow in Tailscale", p).on_press(move |_: &mut Bar| launch(&[&url])))
                            .child(button("share", "Turn on", p).on_press(share)))
                }
                other => {
                    let c = if let Sharing::Failed(e) = other { c.child(text(e.clone()).font(type_::LABEL).color(p.red).w_full().wrap()) } else { c };
                    c.child(row().child(button("share", "Turn on", p).on_press(share)))
                }
            })
        }
    };

    let mut list = col().w_full().gap(10.0);
    let paired = s.store.devices.list();
    for d in paired.iter().filter(|d| !d.revoked) {
        let id = d.id;
        let seen = match d.last_seen_at.map(ago).as_deref() {
            None => "Not used yet".to_string(),
            Some("now") => "Active now".to_string(),
            Some(t) => format!("Last seen {t} ago"),
        };
        list = list.child(row().w_full().px(14.0).py(12.0).gap(10.0).center_y().radius(10.0).fill(p.card).border(1.0, p.border)
            .child(col().grow(1.0).min_w(0.0).gap(2.0)
                .child(text(d.name.clone()).font(type_::TITLE).color(p.text))
                .child(text(seen).font(type_::LABEL).color(p.dim)))
            .child(button(&format!("revoke-{id}"), "Revoke", p).on_press(move |s: &mut Bar| {
                s.store.revoke_device(id);
            })));
    }
    if paired.iter().all(|d| d.revoked) {
        list = list.child(hint("No phones paired.", p));
    }
    page.child(list)
}

fn shortcuts(s: &Bar, p: &Palette, k: &Kit) -> El {
    let keycap = |k: &str| {
        el().h(22.0).px(7.0).radius(5.0).center().fill(p.hover).border(1.0, p.border)
            .child(text(k.to_string()).font(type_::LABEL.family(Family::Mono)).color(p.text))
    };
    let line = |action: &str, keys: &[&str], scope: &str| {
        let mut caps = row().gap(4.0);
        for k in keys {
            caps = caps.child(keycap(k));
        }
        row().w_full().h(34.0).gap(12.0).center_y()
            .child(text(action.to_string()).font(BODY).color(p.text))
            .child(text(scope.to_string()).font(type_::LABEL).color(p.dim))
            .child(spacer())
            .child(caps)
    };
    let me = s.me.clone();
    let message = move |e: &ShortcutError, chord: Option<&Shortcut>| match (e, chord, me.as_ref().zip(chord).and_then(|(me, c)| me.shortcut_owner(c))) {
        (ShortcutError::Conflict, Some(c), Some(owner)) => format!("{} is used by {owner}.", c.keycaps().join(" ")),
        _ => shortcut_error_message(e, chord),
    };
    let recorder = ShortcutRecorder::new("hotkey", &s.prefs.hotkey, |s: &mut Bar| &mut s.prefs.hotkey)
        .label("Open or close the panel")
        .on_change(|s, next, _| set_hotkey(s, next))
        .error_message(message)
        .width(160.0)
        .build(k);
    col().w_full().gap(0.0)
        .child(row().w_full().min_h(34.0).gap(12.0).center_y()
            .child(text("Open or close the panel").font(BODY).color(p.text))
            .child(text("anywhere").font(type_::LABEL).color(p.dim))
            .child(spacer())
            .child(recorder))
        .child(divider(p))
        .child(line("Allow the oldest request", &["⌘", "Y"], "in the panel"))
        .child(line("Allow, don't ask again", &["⌥", "⌘", "Y"], "in the panel"))
        .child(line("Show the whole request", &["⌘", "E"], "in the panel"))
        .child(line("Deny, with an optional reason", &["⌘", "N"], "then ↵"))
        .child(line("Now / History", &["⌘", "1 – 2"], "in the panel"))
        .child(line("Close the panel", &["esc"], "in the panel"))
        .child(divider(p))
        .child(line("Settings", &["⌘", ","], ""))
        .child(line("Quit", &["⌘", "Q"], ""))
}

fn about(p: &Palette) -> El {
    // Same look as AppIcon.icns: navy tile, light tower.
    let navy = |h: u32| {
        let ch = |c: u32| { let c = (c & 0xff) as f32 / 255.0; if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } };
        Color { r: ch(h >> 16), g: ch(h >> 8), b: ch(h), a: 1.0 }
    };
    let tile = el().size(112.0, 112.0).radius(26.0).center()
        .fill(navy(0x1B2140))
        .border(1.0, Color { a: 0.08, ..Color::WHITE })
        .child(icon(&icons::TOWER, 70.0).color(navy(0xE6EAF4)));
    row().w_full().gap(32.0).px(8.0).py(6.0).center_y()
        .child(tile)
        .child(col().grow(1.0).gap(8.0)
            .child(text("Winktower").font(HERO).color(p.text))
            .child(text(format!("Version {}", env!("CARGO_PKG_VERSION"))).font(BODY).color(p.dim))
            .child(el().h(4.0))
            .child(hint("Answer your coding agents from the menu bar or your phone. Free and open source.", p))
            .child(row().gap(8.0).pt(6.0)
                .child(button("quit", "Quit Winktower", p).on_press_tx(|_: &mut Bar, tx: &mut rune::Tx| tx.quit()))))
}
