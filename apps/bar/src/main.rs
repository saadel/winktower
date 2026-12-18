//! Winktower — menu-bar app built on Rune (GPU-rendered, no webview).
//!
//! - Accessory app: no Dock icon. The status item shows how many approvals are waiting.
//! - Clicking it (or ⌘⇧Y anywhere) drops a borderless panel under it, sized to its content.
//!   Losing focus or Esc hides it. ⌘Y / ⌘N answer the oldest request; ⌘1–3 switch tabs.
//! - New requests open the panel, post a notification, or only bump the count, per settings
//!   ([`settings`]). Notifications need the `.app` bundle (`scripts/bundle-mac.sh`).
//! - tower-core's HTTP server runs on a tokio thread ([`bridge`]); store changes reach the UI
//!   through `AppHandle::update`, which is safe from any thread and redraws.
//!
//! Headless snapshots: `agent-tower-bar --list-scenes`,
//! `agent-tower-bar --snap out.png --scene approvals`.

mod bridge;
mod glass;
mod icons;
mod panel;
mod prefs;
mod settings;
mod ui;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use rune::{App, AppHandle, AppSpec, Key, KeyEvent, TextEdit, Tx, WindowOptions};
use tower_core::{Approval, Decision, Snapshot, Store};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Now,
    History,
    /// Unused placeholder kept for exhaustive matches; settings open in their own window.
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 2] = [Tab::Now, Tab::History];
}

/// UI state. Everything the view draws comes from `snap`, `tab` and [`settings::get`].
pub struct Bar {
    pub snap: Snapshot,
    pub store: Arc<Store>,
    pub me: Option<AppHandle<Bar>>,
    pub tab: Tab,
    pub prefs: prefs::Prefs,
    /// The request being denied with a typed reason, and the reason so far.
    pub deny_draft: Option<(Uuid, TextEdit)>,
    /// The request shown in full.
    pub expanded: Option<Uuid>,
    /// Options picked so far: (request, question, option).
    pub picks: HashSet<(Uuid, usize, usize)>,
    /// "Clear" was pressed once.
    pub confirm_clear: bool,
    /// Compact panel: only the waiting request(s), opened by the "Open panel" setting.
    /// Hides itself once nothing is waiting.
    pub focus: bool,
    /// Headless scenes only: draw the settings window in the main window.
    pub scene_prefs: bool,
    /// Forces light or dark (headless scenes); otherwise the appearance setting decides.
    pub dark_override: Option<bool>,
    /// The registered open-panel chord.
    pub hotkey: Option<rune::ShortcutId>,
}

impl Bar {
    /// Answer the oldest pending request.
    fn answer_first(&mut self, decision: Decision) -> bool {
        match self.snap.approvals.first() {
            Some(a) if !a.questions().is_empty() => self.send_answers(a.id),
            Some(a) => self.store.decide(a.id, decision),
            None => false,
        }
    }

    /// Open the "tell the agent why" field for a request.
    pub fn start_deny(&mut self, id: Uuid) {
        self.deny_draft = Some((id, TextEdit::new("")));
        self.refit();
    }

    /// Deny with whatever was typed (nothing typed: a plain deny).
    pub fn send_deny(&mut self) {
        if let Some((id, edit)) = self.deny_draft.take() {
            let reason = edit.text.trim().to_string();
            self.store.decide(id, Decision::Deny { message: (!reason.is_empty()).then_some(reason) });
        }
    }

    /// Pick an option, or drop it. A single-choice question keeps only the last one.
    pub fn pick(&mut self, id: Uuid, question: usize, option: usize, multi: bool) {
        let pick = (id, question, option);
        if self.picks.remove(&pick) {
            return;
        }
        if !multi {
            self.picks.retain(|(a, q, _)| (*a, *q) != (id, question));
        }
        self.picks.insert(pick);
    }

    /// What the picks answer so far: question → labels.
    pub fn answers(&self, a: &Approval) -> BTreeMap<String, String> {
        let picked = |q: usize, o: usize| self.picks.contains(&(a.id, q, o));
        a.questions().into_iter().enumerate().filter_map(|(q, question)| {
            let labels: Vec<_> = question.options.into_iter().enumerate().filter(|(o, _)| picked(q, *o)).map(|(_, c)| c.label).collect();
            (!labels.is_empty()).then(|| (question.question, labels.join(", ")))
        }).collect()
    }

    /// Refused by the store while a question is still open.
    pub fn send_answers(&self, id: Uuid) -> bool {
        self.snap.approvals.iter().find(|a| a.id == id).is_some_and(|a| {
            self.store.decide(id, Decision::Answer { answers: self.answers(a), input: Default::default() })
        })
    }

    pub fn toggle_detail(&mut self, id: Uuid) {
        self.expanded = (self.expanded != Some(id)).then_some(id);
        self.refit();
    }

    pub fn open_link(&self, url: &str) {
        if let Some(me) = &self.me {
            panel::close(me);
        }
        prefs::launch(&[url]);
    }

    /// First press asks, second clears.
    pub fn clear_history(&mut self) {
        if self.confirm_clear {
            self.store.clear_history();
            settings::save_history(&[]);
        }
        self.confirm_clear = !self.confirm_clear;
    }

    pub fn cancel_deny(&mut self) {
        self.deny_draft = None;
        self.refit();
    }

    /// After new data from the server: drop a draft whose request is gone, hide the compact
    /// panel once nothing waits, and resize.
    pub fn after_snapshot(&mut self) {
        let live: HashSet<Uuid> = self.snap.approvals.iter().map(|a| a.id).collect();
        self.picks.retain(|(id, ..)| live.contains(id));
        if let Some((id, _)) = &self.deny_draft
            && !self.snap.approvals.iter().any(|a| a.id == *id)
        {
            self.deny_draft = None;
        }
        if self.focus && self.snap.approvals.is_empty() {
            self.focus = false;
            if let Some(me) = &self.me
                && panel::is_open()
            {
                panel::close(me);
                return;
            }
        }
        self.refit();
    }

    /// Switch tabs and resize the panel to fit.
    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.confirm_clear = false;
        self.refit();
    }

    /// Resize the open panel to its content.
    pub fn refit(&self) {
        if let Some(me) = &self.me
            && panel::is_open()
        {
            panel::place(me, ui::panel_height(self));
        }
    }

    /// Open the full panel on `tab`, or the compact one (`focus`) for a new request.
    pub fn open_panel(&mut self, tab: Tab, focus: bool) {
        self.tab = tab;
        self.focus = focus;
        if let Some(me) = &self.me {
            panel::open(me, ui::panel_height(self));
        }
    }

    pub fn toggle_panel(&mut self) {
        if let Some(me) = self.me.clone() {
            if panel::is_open() && me.is_visible() {
                panel::close(&me);
            } else {
                self.focus = false;
                self.confirm_clear = false;
                if self.snap.sessions.is_empty() {
                    prefs::refresh_agents(self); // the empty panel says what's connected
                }
                prefs::check_tailnet(self); // and whether a paired phone is cut off
                // Requests waiting: always land on them.
                if !self.snap.approvals.is_empty() {
                    self.tab = Tab::Now;
                }
                panel::open(&me, ui::panel_height(self));
            }
        }
    }
}

fn on_key(s: &mut Bar, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let tab_key = |c| Tab::ALL.into_iter().zip(['1', '2']).find(|(_, k)| *k == c).map(|(t, _)| t);
    if ev.key == Key::Escape && s.deny_draft.is_some() {
        s.cancel_deny();
    } else if ev.is_command('y') && ev.mods.alt {
        s.answer_first(Decision::AllowAlways { permissions: Vec::new() });
    } else if ev.is_command('y') {
        s.answer_first(Decision::Allow);
    } else if ev.is_command('n') {
        // Deny asks for a reason; Return with nothing typed is a plain deny.
        if let Some(id) = s.snap.approvals.first().filter(|a| a.questions().is_empty()).map(|a| a.id) {
            s.start_deny(id);
        }
    } else if ev.is_command('e') {
        if let Some(id) = s.snap.approvals.first().map(|a| a.id) {
            s.toggle_detail(id);
        }
    } else if ev.is_command(',') {
        prefs::open(s);
    } else if ev.is_command('q') {
        tx.quit();
    } else if let Some(tab) = ['1', '2'].into_iter().find(|c| ev.is_command(*c)).and_then(tab_key) {
        s.set_tab(tab);
    } else if ev.key == Key::Escape {
        tx.close_window();
        panel::set_open(false);
    } else {
        return false;
    }
    true
}

fn main() {
    // Rune's tooling flags (--snap, --tree, --list-scenes, ...) render headless: no server,
    // no tray, no settings on disk.
    let headless = std::env::args().skip(1).any(|a| a.starts_with("--"));
    if !headless {
        settings::load();
    }
    let store = Store::new();

    let spec = AppSpec::<Bar> {
        on_key: Some(on_key),
        scenes: ui::SCENES,
        ..AppSpec::new("Winktower", (ui::PANEL_W, 220.0), || unreachable!(), ui::view)
    };
    let app = App::new(spec).windowless().accessory().configured_options(WindowOptions::launcher_panel())
        .compositor(glass::Edge::default());
    let app = app
        .on_focus(|_, focused, tx| {
            if !focused {
                tx.close_window();
                panel::set_open(false);
            }
        });
    let me = app.handle();

    let init_store = store.clone();
    let init_me = (!headless).then(|| me.clone());
    let ready_me = me.clone();
    app.init(move || Bar {
        snap: init_store.snapshot(),
        store: init_store,
        me: init_me,
        tab: Tab::Now,
        prefs: {
            let mut p = prefs::Prefs::default();
            p.hotkey = rune_kit::ShortcutRecorderState::new(settings::get().hotkey.parse().ok());
            p
        },
        deny_draft: None,
        expanded: None,
        picks: HashSet::new(),
        confirm_clear: false,
        focus: false,
        scene_prefs: false,
        dark_override: None,
        hotkey: None,
    })
    .on_ready(move |_| {
        // Runs once the event loop is up (Rune's advice for tray, network and slow setup).
        if headless || panel::installed() {
            return;
        }
        panel::install_tray(ready_me.clone());
        // Registered at runtime (not headless) so it can change, and so snapshots work while
        // the real app holds it.
        ready_me.update(|s, _| {
            let chord = settings::get().hotkey.parse().ok();
            if let Err(e) = prefs::set_hotkey(s, chord.as_ref()) {
                eprintln!("winktower: couldn't register {}: {e}", settings::get().hotkey);
            }
        });
        bridge::start(store.clone(), ready_me.clone());
    })
    .run();
}
