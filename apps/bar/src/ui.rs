//! The dropdown's view (Now and History tabs), the shared palette, the panel's height
//! estimate and the headless scenes.

use chrono::{DateTime, Duration, Local, Utc};
use rune::tok::{self, Family, type_};
use rune::{Color, Cx, El, ScrollSpec, TextEdit, Transition, col, el, icon, row, spacer, text, text_input};
use tower_core::{Agent, Approval, Choice, Decision, HistoryEntry, Outcome, Question, Session, SessionState, Snapshot, tailnet::Tailnet};

use crate::{Bar, Tab, glass, icons, prefs, settings};

pub const PANEL_W: f32 = 340.0;

// Layout constants, shared by the view and `panel_height` so the panel fits its content.
const HEADER_H: f32 = 44.0;
const TABS_H: f32 = 34.0;
const SECTION_H: f32 = 24.0;
const GAP: f32 = 6.0;
const PAD: f32 = 8.0;
const CARD_PAD: f32 = 10.0;
const META_H: f32 = 16.0;
const LINE_H: f32 = 15.0;
const BUTTON_H: f32 = 26.0;
const SESSION_H: f32 = 38.0;
/// Extra height for a session's closing message: two lines.
const MESSAGE_H: f32 = 2.0 * LINE_H + 6.0;
const HISTORY_H: f32 = 44.0;
const FOOTER_H: f32 = 30.0;
const MORE_H: f32 = 18.0;
const RULE_H: f32 = 16.0;
/// An expanded request scrolls past this height.
const DETAIL_MAX_H: f32 = 240.0;
const DRAFT_H: f32 = 30.0;
const COMPACT_HEADER_H: f32 = 36.0;
const EMPTY_H: f32 = 176.0;
const NOTICE_H: f32 = 34.0;
const MIN_H: f32 = 150.0;
const MAX_H: f32 = 540.0;
/// Characters of mono text per summary line at this width (12pt mono ≈ 7.2pt per glyph).
const SUMMARY_CHARS: usize = 40;
/// Longest request text drawn; the rest is counted, not silently dropped.
const DETAIL_CHARS: usize = 20_000;
/// History rows drawn in the panel (the rest stay on disk).
const HISTORY_SHOWN: usize = 50;

/// Height the panel needs for its current tab, clamped; past the max the body scrolls.
pub fn panel_height(s: &Bar) -> f32 {
    let snap = &s.snap;
    if s.focus && !snap.approvals.is_empty() {
        let a = &snap.approvals[0];
        return (COMPACT_HEADER_H + card_h(s, a) + PAD).min(MAX_H);
    }
    let mut h = HEADER_H + TABS_H + PAD;
    match s.tab {
        Tab::Now | Tab::Settings => {
            if !snap.approvals.is_empty() {
                for a in &snap.approvals {
                    h += card_h(s, a) + GAP;
                }
            }
            let sessions = other_sessions(snap);
            let others = sessions.len();
            if others > 0 {
                h += sessions.iter().map(|x| session_h(x) + 2.0).sum::<f32>();
                if !snap.approvals.is_empty() {
                    h += SECTION_H;
                }
            }
            if others == 0 && snap.approvals.is_empty() {
                h += EMPTY_H;
            }
            if prefs::phone_cut_off(s) {
                h += NOTICE_H + GAP;
            }
        }
        Tab::History => {
            let n = snap.history.len().min(HISTORY_SHOWN);
            h += if n == 0 { EMPTY_H } else { by_day(snap).len() as f32 * SECTION_H + n as f32 * (HISTORY_H + 2.0) + FOOTER_H };
        }
    }
    h.clamp(MIN_H, MAX_H)
}

fn draft_for<'a>(s: &'a Bar, a: &Approval) -> Option<&'a TextEdit> {
    s.deny_draft.as_ref().filter(|(id, _)| *id == a.id).map(|(_, e)| e)
}

/// Lines `s` wraps to in the panel.
fn lines(s: &str) -> usize {
    s.lines().map(|l| l.chars().count().div_ceil(SUMMARY_CHARS).max(1)).sum::<usize>().max(1)
}

/// The whole request, when the two-line summary doesn't already say it all.
fn detail(a: &Approval) -> Option<String> {
    let full = a.detail();
    (full != a.summary || lines(&full) > 2).then(|| {
        let more = full.chars().count().saturating_sub(DETAIL_CHARS);
        if more == 0 { return full; }
        let cut: String = full.chars().take(DETAIL_CHARS).collect();
        format!("{cut}\n… {more} more characters. Hand this back to read it in {}.", a.agent.label())
    })
}

/// Height of one request card.
fn card_h(s: &Bar, a: &Approval) -> f32 {
    let questions = a.questions();
    if !questions.is_empty() {
        let body: f32 = questions.iter().map(|q| {
            LINE_H * prose_lines(&q.question) + q.options.iter().map(|o| option_h(o) + 4.0).sum::<f32>() + GAP
        }).sum();
        return CARD_PAD * 2.0 + META_H + GAP + body + 4.0 + BUTTON_H;
    }
    let full = detail(a);
    let body = match &full {
        Some(d) if s.expanded == Some(a.id) => {
            let rule = if a.always_label.is_some() { RULE_H + GAP } else { 0.0 };
            detail_h(d) + MORE_H + rule
        }
        _ => LINE_H * lines(&a.summary).min(2) as f32 + if full.is_some() { MORE_H } else { 0.0 },
    };
    let actions = if draft_for(s, a).is_some() { 2.0 + DRAFT_H + 6.0 + BUTTON_H } else { 4.0 + BUTTON_H };
    CARD_PAD * 2.0 + META_H + GAP + body + 12.0 + GAP + actions
}

/// Lines of label text, which is narrower than mono.
fn prose_lines(s: &str) -> f32 {
    s.lines().map(|l| l.chars().count().div_ceil(46).max(1)).sum::<usize>().max(1) as f32
}

fn option_h(o: &Choice) -> f32 {
    12.0 + LINE_H + if o.description.is_empty() { 0.0 } else { LINE_H * prose_lines(&o.description) }
}

fn detail_h(d: &str) -> f32 {
    (LINE_H * lines(d) as f32).min(DETAIL_MAX_H)
}

/// The compact panel ("Open panel" setting): just the oldest waiting request.
fn compact(s: &Bar, p: &Palette) -> El {
    let snap = &s.snap;
    let a = &snap.approvals[0];
    let more = snap.approvals.len() - 1;
    let title = if more > 0 { format!("{} needs you · {more} more", a.project) } else { format!("{} needs you", a.project) };
    let root = col().key("root").w_full().h_full()
        .child(row().key("compact-header").w_full().h(COMPACT_HEADER_H).pl(12.0).pr(6.0).gap(8.0).center_y()
            .child(icon(&icons::TOWER_AWAKE, 16.0).color(p.amber))
            .child(text(title).font(type_::LABEL).color(p.text).truncate())
            .child(spacer())
            .child(el().key("show-all").role("button").label("Show all").focusable(true)
                .h(22.0).px(8.0).radius(6.0).center().hover_fill(p.hover)
                .child(text("Show all").font(type_::LABEL).color(p.dim))
                .on_press(|s: &mut Bar| { s.focus = false; s.refit(); })))
        .child(col().key("compact-body").w_full().grow(1.0).scroll(ScrollSpec::default()).px(PAD).pb(PAD)
            .child(approval_card(s, a, true, p)));
    glass::surface(p, root)
}

/// Sessions not already shown as an approval card.
fn other_sessions(snap: &Snapshot) -> Vec<&Session> {
    snap.sessions.iter().filter(|s| !snap.approvals.iter().any(|a| a.session_key == s.key)).collect()
}

pub struct Palette {
    pub dark: bool,
    pub bg: Color,
    pub card: Color,
    pub border: Color,
    pub code: Color,
    pub text: Color,
    pub dim: Color,
    pub hover: Color,
    pub press: Color,
    /// Neutral button fill, visible on both `bg` and `card`.
    pub button: Color,
    pub amber: Color,
    pub green: Color,
    pub on_green: Color,
    pub red: Color,
    pub on_red: Color,
    pub blue: Color,
}

impl Palette {
    /// The palette for this frame: scene override, then the appearance setting, then the system.
    pub fn of(s: &Bar, cx: &Cx<Bar>) -> Self {
        let dark = s.dark_override.or(settings::get().appearance.dark()).unwrap_or_else(|| cx.system_dark());
        Self::new(dark)
    }

    fn new(dark: bool) -> Self {
        let t = tok::theme(dark);
        // Rune colours are linear; these are sRGB hex.
        let rgb = |h: &str| {
            let v = u32::from_str_radix(h.trim_start_matches('#'), 16).expect("palette hex");
            let ch = |shift: u32| {
                let c = ((v >> shift) & 0xff) as f32 / 255.0;
                if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            Color { r: ch(16), g: ch(8), b: ch(0), a: 1.0 }
        };
        let base = Palette {
            dark,
            bg: t.bg,
            card: t.card,
            border: t.card_border,
            code: t.bg,
            text: t.text,
            dim: t.text_secondary,
            hover: t.hover,
            press: t.press,
            button: Color::BLACK.alpha(0.07),
            amber: rgb("#B06A00"),
            green: rgb("#1E8A55"),
            on_green: Color::WHITE,
            red: rgb("#D0342C"),
            on_red: Color::WHITE,
            blue: rgb("#2F6FDB"),
        };
        if dark {
            Palette {
                code: t.bg.alpha(0.7),
                amber: rgb("#F2B35B"),
                green: rgb("#5CCB93"),
                on_green: rgb("#062114"),
                red: rgb("#F47A72"),
                on_red: rgb("#2B0705"),
                button: Color::WHITE.alpha(0.1),
                press: Color::WHITE.alpha(0.16),
                blue: rgb("#7FA8FF"),
                ..base
            }
        } else {
            base
        }
    }
}

pub fn view(s: &Bar, cx: &mut Cx<Bar>) -> El {
    // Headless scenes of the settings window render through the main window.
    if s.scene_prefs {
        return prefs::view(s, cx);
    }
    let mut p = Palette::of(s, cx);
    p.card = p.card.alpha(0.8); // a hint of the glass behind
    cx.foreground(p.text);
    let snap = &s.snap;
    if s.focus && !snap.approvals.is_empty() {
        return compact(s, &p);
    }

    let body = match s.tab {
        Tab::History => history_body(snap, &p),
        _ => now_body(s, &p),
    };
    let mut root = col().key("root").w_full().h_full()
        .child(header(snap, &p))
        .child(tabs(s, &p))
        .child(body);
    match s.tab {
        Tab::History if !snap.history.is_empty() => root = root.child(history_footer(s, &p)),
        Tab::History => {}
        _ => {}
    }
    glass::surface(&p, root)
}

fn header(snap: &Snapshot, p: &Palette) -> El {
    let working = snap.sessions.iter().filter(|s| s.state == SessionState::Working).count();
    let (status, color) = match snap.approvals.len() {
        0 if working > 0 => (format!("{working} working"), p.blue),
        0 => ("All quiet".to_string(), p.dim),
        1 => ("1 waiting".to_string(), p.amber),
        n => (format!("{n} waiting"), p.amber),
    };
    let (mode_label, mode_color) = match snap.policy_mode {
        tower_core::PolicyMode::Guardrail => ("Guardrail", p.green),
        tower_core::PolicyMode::Strict => ("Strict", p.amber),
        tower_core::PolicyMode::Ask => ("Ask", p.dim),
    };
    row().key("header").w_full().h(HEADER_H).pl(14.0).pr(8.0).gap(8.0).center_y()
        .child(icon(if snap.approvals.is_empty() { &icons::TOWER } else { &icons::TOWER_AWAKE }, 18.0).color(p.text))
        .child(text("Winktower").font(type_::TITLE).color(p.text))
        .child(el().key("policy-mode").role("button").label(format!("Policy: {mode_label}")).help("Auto-approve settings").focusable(true)
            .h(18.0).px(6.0).radius(99.0)
            .fill(mode_color.alpha(0.14)).hover_fill(mode_color.alpha(0.22)).center()
            .child(text(mode_label).font(type_::LABEL).color(mode_color))
            .on_press(|s: &mut Bar| {
                s.prefs.page = prefs::Page::Requests;
                prefs::open(s);
            }))
        .child(spacer())
        .child(text(status).font(type_::LABEL).color(color))
        .child(
            el().key("open-settings").role("button").label("Settings").help("Settings  ⌘,").focusable(true)
                .size(28.0, 28.0).radius(7.0).center().hover_fill(p.hover)
                .child(icon(&icons::GEAR, 15.0).color(p.dim))
                .on_press(|s: &mut Bar| prefs::open(s)),
        )
}

fn tabs(s: &Bar, p: &Palette) -> El {
    // One segmented track; the selected half is a raised pill. No hover tint: the pointer
    // cursor is enough, and tinting made the two halves flicker against each other.
    let tab = |t: Tab, label: String, key: &'static str| {
        let on = s.tab == t || (t == Tab::Now && s.tab == Tab::Settings);
        let mut seg = el().key(key).role("tab").label(label.clone()).focusable(true)
            .grow(1.0).h(24.0).radius(6.0).center()
            .child(text(label).font(type_::LABEL).color(if on { p.text } else { p.dim }))
            .on_press(move |s: &mut Bar| s.set_tab(t));
        if on {
            seg = seg.fill(if p.dark { p.press } else { p.card });
        }
        seg
    };
    row().key("tabs").w_full().h(TABS_H).px(PAD).pb(6.0).center_y().child(
        row().key("tab-track").w_full().h(28.0).px(2.0).gap(2.0).radius(8.0).center_y()
            .fill(p.button.alpha(p.button.a * 0.7))
            .child(tab(Tab::Now, "Now".into(), "tab-now"))
            .child(tab(Tab::History, "History".into(), "tab-history")),
    )
}

// ---------------------------------------------------------------------------------------------
// Now

fn now_body(s: &Bar, p: &Palette) -> El {
    let snap = &s.snap;
    let mut body = col().key("body-now").w_full().grow(1.0).scroll(ScrollSpec::default()).px(PAD);
    if prefs::phone_cut_off(s) {
        body = body.child(row().key("phone-cut-off").role("button").label("Fix the phone connection").focusable(true)
            .w_full().h(NOTICE_H).mb(GAP).px(10.0).gap(8.0).center_y().radius(8.0).fill(p.card).hover_fill(p.hover).border(1.0, p.border)
            .child(icon(&icons::PHONE, 13.0).color(p.amber))
            .child(text("Your phone can't reach this Mac").font(type_::LABEL).color(p.text))
            .child(spacer())
            .child(text("Fix").font(type_::LABEL).color(p.blue))
            .on_press(|s: &mut Bar| {
                s.prefs.page = prefs::Page::Devices;
                prefs::open(s);
            }));
    }
    if !snap.approvals.is_empty() {
        let mut cards = col().key("approvals").w_full().gap(GAP);
        for (i, a) in snap.approvals.iter().enumerate() {
            cards = cards.child(approval_card(s, a, i == 0, p));
        }
        body = body.child(cards);
    }
    let others = other_sessions(snap);
    if !others.is_empty() {
        // Alone, the list needs no heading.
        if !snap.approvals.is_empty() {
            body = body.child(section("Sessions", p));
        }
        let mut rows = col().key("sessions").w_full().gap(2.0);
        for sess in others {
            rows = rows.child(session_row(sess, p));
        }
        body = body.child(rows);
    } else if snap.approvals.is_empty() {
        let untrusted = s.prefs.agents.iter().find(|a| a.untrusted);
        let connected: Vec<_> = s.prefs.agents.iter().filter(|a| a.installed).map(|a| a.agent.label()).collect();
        let setup = |label| prefs::button("setup-agents", label, p).on_press(|s: &mut Bar| {
            s.prefs.page = prefs::Page::Agents;
            prefs::open(s);
        });
        body = body.child(match connected.as_slice() {
            _ if let Some(h) = untrusted => empty("One step left", format!("Trust Winktower in {}, so it can ask here.", h.agent.label()), p)
                .child(setup("Finish setup")),
            [] => empty("No agents connected", "Connect one to see its requests here.".into(), p).child(setup("Connect an agent")),
            [one] => empty("All quiet", format!("{one} is connected. Its requests show up here."), p),
            [a, b] => empty("All quiet", format!("{a} and {b} are connected."), p),
            many => empty("All quiet", format!("{} agents are connected.", many.len()), p),
        });
    }
    body
}

fn section(label: impl Into<String>, p: &Palette) -> El {
    let label = label.into();
    row().key(format!("section-{label}")).w_full().h(SECTION_H).px(6.0).center_y()
        .child(text(label).font(type_::LABEL).color(p.dim))
}

fn approval_card(s: &Bar, a: &Approval, first: bool, p: &Palette) -> El {
    let id = a.id;
    let draft = draft_for(s, a);
    let button = |key: String, label: String, fill: Color, hover: Color, fg: Color| {
        el().key(key).role("button").label(label.clone()).focusable(true)
            .h(BUTTON_H).px(11.0).radius(6.0).center()
            .fill(fill).hover_fill(hover)
            .child(text(label).font(type_::LABEL).color(fg))
    };
    let agent = a.agent.label();
    let questions = a.questions();

    let actions = match draft {
        _ if !questions.is_empty() => {
            let ready = s.answers(a).len() == questions.len();
            row().w_full().gap(6.0).pt(4.0)
                .child(button(format!("elsewhere-{id}"), format!("Answer in {agent}"), Color::TRANSPARENT, p.hover, p.dim)
                    .help("To type your own answer")
                    .on_press(move |s: &mut Bar| { s.store.decide(id, Decision::Ask); }))
                .child(spacer())
                .child(button(format!("send-{id}"), if first { "Send  ⌘Y".into() } else { "Send".into() },
                    if ready { p.green } else { p.button }, if ready { p.green.alpha(0.85) } else { p.button }, if ready { p.on_green } else { p.dim })
                    .on_press(move |s: &mut Bar| { s.send_answers(id); }))
        }
        // Deny with a reason: the field takes focus; Return sends, Esc cancels.
        Some(edit) => col().w_full().gap(6.0).pt(2.0)
            .child(text_input(edit, type_::BODY)
                .key(format!("reason-{id}")).single_line().autofocus()
                .placeholder(format!("Tell {agent} what to do instead (optional)"), p.dim)
                .w_full().px(8.0).py(7.0).radius(6.0).fill(p.code).border(1.0, p.border)
                .on_edit(|s: &mut Bar| &mut s.deny_draft.as_mut().expect("draft open").1)
                .on_submit(|s: &mut Bar, _| s.send_deny()))
            .child(row().w_full().gap(4.0).wrap().center_y()
                .child(quick_deny_chip(id, "Explain first", p))
                .child(quick_deny_chip(id, "Dry run only", p))
                .child(quick_deny_chip(id, "Ask before editing", p)))
            .child(row().w_full().gap(6.0).center_y()
                .child(text("↵ deny · esc cancel").font(type_::LABEL).color(p.dim))
                .child(spacer())
                .child(button(format!("cancel-{id}"), "Cancel".into(), Color::TRANSPARENT, p.hover, p.dim)
                    .on_press(|s: &mut Bar| s.cancel_deny()))
                .child(button(format!("send-deny-{id}"), "Deny".into(), p.red, p.red.alpha(0.85), p.on_red)
                    .on_press(|s: &mut Bar| s.send_deny()))),
        None => {
            let mut row_ = row().w_full().gap(6.0).pt(4.0);
            if let Some(rule) = a.always_label() {
                row_ = row_.child(
                    button(format!("always-{id}"), "Don't ask again".into(), Color::TRANSPARENT, p.hover, p.green)
                        .help(format!("Allow, and allow {rule}{}", if first { "  ⌥⌘Y" } else { "" }))
                        .on_press(move |s: &mut Bar| {
                            s.store.decide(id, Decision::AllowAlways { permissions: Vec::new() });
                        }),
                );
            }
            row_.child(spacer())
                .child(button(format!("deny-{id}"), if first { "Deny  ⌘N".into() } else { "Deny".into() }, p.button, p.press, p.text)
                    .help(format!("Deny, and optionally tell {agent} why"))
                    .on_press(move |s: &mut Bar| s.start_deny(id)))
                .child(button(format!("allow-{id}"), if first { "Allow  ⌘Y".into() } else { "Allow".into() }, p.green, p.green.alpha(0.85), p.on_green)
                    .on_press(move |s: &mut Bar| { s.store.decide(id, Decision::Allow); }))
        }
    };

    let mut meta = row().h(META_H).gap(6.0).center_y()
        .child(icons::logo_el(a.agent, 13.0, p.amber))
        .child(text(a.project.clone()).font(type_::LABEL).color(p.text))
        .child(text(format!("{agent} {}", a.headline())).font(type_::LABEL).color(p.dim).truncate())
        .child(spacer());
    match a.risk {
        tower_core::model::Risk::High => {
            meta = meta.child(
                el().px(6.0).py(2.0).radius(99.0).fill(p.red.alpha(0.14))
                    .child(text("High risk").font(type_::LABEL).color(p.red)),
            );
        }
        tower_core::model::Risk::Medium => {
            meta = meta.child(
                el().px(6.0).py(2.0).radius(99.0).fill(p.amber.alpha(0.14))
                    .child(text("Medium").font(type_::LABEL).color(p.amber)),
            );
        }
        tower_core::model::Risk::Normal => {}
    }
    meta = meta
        .child(text(ago(a.created_at)).font(type_::LABEL).color(p.dim))
        .child(el().key(format!("ask-{id}")).role("button").label(format!("Ask in {agent}")).focusable(true)
            .help(format!("Hand back: answer in {agent} itself"))
            .size(20.0, 20.0).radius(5.0).center().hover_fill(p.hover)
            .child(icon(&icons::RETURN, 12.0).color(p.dim))
            .on_press(move |s: &mut Bar| { s.store.decide(id, Decision::Ask); }));

    col().key(format!("approval-{id}")).w_full().px(CARD_PAD).py(CARD_PAD).gap(GAP).radius(10.0)
        .fill(p.card).border(1.0, p.border)
        .transition(Transition::offset(0.0, -6.0).combined(Transition::opacity()))
        .child(meta)
        .child(if questions.is_empty() { request_text(s, a, first, p) } else { question_list(s, id, &questions, p) })
        .child(actions)
}

fn quick_deny_chip(id: uuid::Uuid, reason: &'static str, p: &Palette) -> El {
    el().key(format!("chip-{id}-{reason}")).role("button").label(reason).focusable(true)
        .px(8.0).py(3.0).radius(99.0).fill(p.code).hover_fill(p.hover).border(1.0, p.border)
        .child(text(reason).font(type_::LABEL).color(p.dim))
        .on_press(move |s: &mut Bar| {
            s.deny_draft = None;
            s.store.decide(id, Decision::Deny { message: Some(reason.into()) });
        })
}

/// Claude's questions, each with its options to pick from.
fn question_list(s: &Bar, id: uuid::Uuid, questions: &[Question], p: &Palette) -> El {
    questions.iter().enumerate().fold(col().w_full().gap(GAP), |list, (q, question)| {
        let multi = question.multi_select;
        let options = question.options.iter().enumerate().fold(col().w_full().gap(4.0), |options, (o, choice)| {
            let on = s.picks.contains(&(id, q, o));
            let mark = el().size(14.0, 14.0).radius(if multi { 4.0 } else { 7.0 }).mt(1.0).center()
                .border(1.0, if on { p.blue } else { p.dim }).fill(if on { p.blue } else { Color::TRANSPARENT });
            let mut words = col().grow(1.0).min_w(0.0).child(text(choice.label.clone()).font(type_::LABEL).color(p.text).w_full().truncate());
            if !choice.description.is_empty() {
                words = words.child(text(choice.description.clone()).font(type_::LABEL).color(p.dim).w_full().wrap());
            }
            options.child(row().key(format!("pick-{id}-{q}-{o}")).role(if multi { "checkbox" } else { "radio" }).label(choice.label.clone()).focusable(true)
                .w_full().min_h(option_h(choice)).px(8.0).py(6.0).gap(8.0).radius(6.0)
                .fill(p.code).hover_fill(p.hover)
                .child(if on { mark.child(icon(&icons::CHECK, 10.0).color(p.card)) } else { mark })
                .child(words)
                .on_press(move |s: &mut Bar| s.pick(id, q, o, multi)))
        });
        list.child(col().w_full().gap(4.0)
            .child(text(question.question.clone()).font(type_::LABEL).color(p.text).w_full().wrap())
            .child(options))
    })
}

/// What is being approved: two lines, and the whole thing one press away.
fn request_text(s: &Bar, a: &Approval, first: bool, p: &Palette) -> El {
    let mono = |t: String| text(t).font(type_::MONO_CAPTION.family(Family::Mono)).color(p.text).w_full().wrap();
    let block = col().w_full().px(8.0).py(6.0).radius(6.0).fill(p.code);
    let Some(full) = detail(a) else { return block.child(mono(a.summary.clone())) };
    let id = a.id;
    let open = s.expanded == Some(id);
    let n = lines(&full);
    let label = match (open, n) {
        (true, _) => "Show less".to_string(),
        (_, 1) => "Show details".to_string(),
        _ => format!("Show all {n} lines"),
    };
    let toggle = row().key(format!("expand-{id}")).role("button").label(label.clone()).focusable(true)
        .w_full().h(MORE_H).items_end()
        .child(text(label).font(type_::LABEL).color(p.blue))
        .child(spacer())
        .child(text(if first { "⌘E" } else { "" }).font(type_::LABEL).color(p.dim))
        .on_press(move |s: &mut Bar| s.toggle_detail(id));
    if !open {
        return block.child(mono(a.summary.clone()).max_lines(2)).child(toggle);
    }
    let mut out = block.child(col().key(format!("detail-{id}")).w_full().h(detail_h(&full)).scroll(ScrollSpec::default())
        .child(mono(full).selectable(true))).child(toggle);
    if let Some(rule) = &a.always_label {
        out = out.gap(GAP).child(text(format!("Don't ask again allows {rule}")).font(type_::LABEL).color(p.dim).w_full().h(RULE_H).truncate_middle());
    }
    out
}

fn session_h(s: &Session) -> f32 {
    SESSION_H + if s.last_message.is_some() { MESSAGE_H } else { 0.0 }
}

fn session_row(s: &Session, p: &Palette) -> El {
    let (color, label) = match s.state {
        SessionState::Working => (p.blue, "Working"),
        SessionState::NeedsApproval => (p.amber, "Needs approval"),
        SessionState::WaitingForInput => (p.green, "Your turn"),
        SessionState::Done => (p.dim, "Done"),
    };
    let detail = match &s.last_tool {
        Some(tool) => format!("{} · {label} · {tool}", s.agent.label()),
        None => format!("{} · {label}", s.agent.label()),
    };
    let mut words = col().grow(1.0).min_w(0.0).gap(1.0)
        .child(text(s.project.clone()).font(type_::LABEL).color(p.text).truncate())
        .child(text(detail).font(type_::LABEL).color(p.dim).truncate());
    if let Some(m) = &s.last_message {
        let m = m.split_whitespace().collect::<Vec<_>>().join(" ");
        words = words.child(text(m).font(type_::LABEL).color(p.text).w_full().wrap().max_lines(2));
    }
    let row = row().key(format!("session-{}", s.key)).w_full().h(session_h(s)).px(8.0).gap(10.0).center_y().radius(8.0)
        .hover_fill(p.hover)
        .label(s.cwd.clone().unwrap_or_default())
        .child(icons::logo_el(s.agent, 18.0, color))
        .child(words)
        .child(text(ago(s.updated_at)).font(type_::LABEL).color(p.dim).shrink_by(0.0));
    let Some(url) = claude_link(&s.key) else { return row };
    row.role("button").focusable(true).help("Open in Claude desktop")
        .label(format!("Open in Claude desktop. {} {label}. {}", s.project, s.last_message.as_deref().unwrap_or_default()))
        .on_press(move |s: &mut Bar| s.open_link(&url))
}

// ---------------------------------------------------------------------------------------------
// History

fn history_body(snap: &Snapshot, p: &Palette) -> El {
    let body = col().key("body-history").w_full().grow(1.0).scroll(ScrollSpec::default()).px(PAD);
    if snap.history.is_empty() {
        let hint = if settings::get().keep_history {
            "Answered requests show up here, with what happened to each."
        } else {
            "History is off. Turn it on in Settings → General."
        };
        return body.child(empty("No history yet", hint.into(), p));
    }
    by_day(snap).into_iter().fold(body, |body, (day, entries)| {
        let rows = entries.into_iter().fold(col().key(format!("history-{day}")).w_full().gap(2.0), |rows, h| rows.child(history_row(h, p)));
        body.child(section(day, p)).child(rows)
    })
}

/// The shown history grouped by day, newest first.
fn by_day(snap: &Snapshot) -> Vec<(String, Vec<&HistoryEntry>)> {
    let mut days: Vec<(String, Vec<&HistoryEntry>)> = Vec::new();
    for h in snap.history.iter().take(HISTORY_SHOWN) {
        let day = day_label(h.closed_at);
        match days.last_mut() {
            Some((d, entries)) if *d == day => entries.push(h),
            _ => days.push((day, vec![h])),
        }
    }
    days
}

fn outcome_style(o: Outcome, p: &Palette) -> (&'static rune::Icon, Color) {
    match o {
        Outcome::Allowed | Outcome::AllowedAlways | Outcome::AutoAllowed | Outcome::Answered => (&icons::CHECK, p.green),
        Outcome::Denied | Outcome::AutoDenied => (&icons::CROSS, p.red),
        Outcome::Asked | Outcome::Withdrawn => (&icons::RETURN, p.dim),
        Outcome::TimedOut => (&icons::CLOCK, p.amber),
    }
}

fn history_row(h: &HistoryEntry, p: &Palette) -> El {
    let a = &h.approval;
    let (glyph, color) = outcome_style(h.outcome, p);
    let from = h.answered_by.as_ref().map(|d| format!(" from {}", d.name)).unwrap_or_default();
    let detail = format!("{}{from} · {} · {}", h.outcome.label(), a.project, a.tool_label());
    let row = row().key(format!("history-{}", a.id)).w_full().h(HISTORY_H).px(8.0).gap(10.0).center_y().radius(8.0)
        .hover_fill(p.hover)
        .label(format!("{}: {} in {}", h.outcome.label(), a.summary, a.project))
        .child(el().size(22.0, 22.0).radius(11.0).fill(color.alpha(0.16)).center()
            .child(icon(glyph, 12.0).color(color)))
        .child(col().grow(1.0).min_w(0.0).gap(2.0)
            .child(text(a.summary.clone()).font(type_::MONO_CAPTION.family(Family::Mono)).color(p.text).truncate())
            .child(text(detail).font(type_::LABEL).color(p.dim).truncate()))
        .child(text(h.closed_at.with_timezone(&Local).format("%H:%M").to_string()).font(type_::LABEL).color(p.dim).shrink_by(0.0));
    let Some(url) = claude_link(&a.session_key) else { return row };
    row.role("button").focusable(true).help("Open in Claude desktop")
        .label(format!("Open in Claude desktop. {}: {} in {}", h.outcome.label(), a.summary, a.project))
        .on_press(move |s: &mut Bar| s.open_link(&url))
}

/// Claude desktop's link to a session's thread. Other agents have none yet.
fn claude_link(session_key: &str) -> Option<String> {
    let id = session_key.strip_prefix("claude:")?.parse::<uuid::Uuid>().ok()?;
    Some(format!("claude://resume?session={id}"))
}

fn history_footer(s: &Bar, p: &Palette) -> El {
    let snap = &s.snap;
    let today = Local::now().date_naive();
    let (mut allowed, mut denied, mut other) = (0, 0, 0);
    for h in snap.history.iter().filter(|h| h.closed_at.with_timezone(&Local).date_naive() == today) {
        match h.outcome {
            Outcome::Allowed | Outcome::AllowedAlways | Outcome::AutoAllowed => allowed += 1,
            Outcome::Denied | Outcome::AutoDenied => denied += 1,
            _ => other += 1,
        }
    }
    let mut summary = format!("Today: {allowed} allowed · {denied} denied");
    if other > 0 {
        summary.push_str(&format!(" · {other} other"));
    }
    row().key("history-footer").w_full().h(FOOTER_H).pl(14.0).pr(8.0).center_y()
        .child(text(summary).font(type_::LABEL).color(p.dim))
        .child(spacer())
        .child(clear_button(s, p))
}

/// Clearing can't be undone, so it takes a second press.
pub fn clear_button(s: &Bar, p: &Palette) -> El {
    let (label, color) = if s.confirm_clear { ("Clear all history?", p.red) } else { ("Clear", p.dim) };
    el().key("clear-history").role("button").label(label).focusable(true)
        .h(22.0).px(9.0).radius(6.0).center().hover_fill(p.hover)
        .child(text(label).font(type_::LABEL).color(color))
        .on_press(|s: &mut Bar| s.clear_history())
}

// ---------------------------------------------------------------------------------------------

fn empty(title: &'static str, hint: String, p: &Palette) -> El {
    col().key("empty").w_full().h(EMPTY_H).center().gap(8.0).px(16.0)
        .child(icon(&icons::TOWER_ASLEEP, 52.0).color(p.dim))
        .child(text(title).font(type_::TITLE).color(p.text))
        .child(text(hint).font(type_::LABEL).color(p.dim).w_full().wrap().align(rune::Align::Center))
}

pub fn ago(t: DateTime<Utc>) -> String {
    let s = (Utc::now() - t).num_seconds().max(0);
    match s {
        0..60 => "now".into(),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

fn day_label(t: DateTime<Utc>) -> String {
    let day = t.with_timezone(&Local).date_naive();
    match (Local::now().date_naive() - day).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => day.format("%A, %b %-d").to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Headless scenes: `agent-tower-bar --snap out.png --scene approvals`

pub const SCENES: &[(&str, fn(&mut Bar))] = &[
    ("approvals", |s| { s.snap = demo(true); s.dark_override = Some(true); }),
    ("approvals-light", |s| { s.snap = demo(true); s.dark_override = Some(false); }),
    ("sessions", |s| {
        s.snap = demo(false);
        let mut oc = s.snap.sessions[0].clone();
        (oc.key, oc.agent, oc.project, oc.last_tool) = ("f".into(), Agent::OpenCode, "billing".into(), Some("edit".into()));
        oc.updated_at -= Duration::seconds(40);
        s.snap.sessions.insert(1, oc);
        s.dark_override = Some(true);
    }),
    ("expanded", |s| { s.snap = demo(true); s.expanded = Some(s.snap.approvals[0].id); s.dark_override = Some(true); }),
    ("empty", |s| { s.snap = Snapshot::default(); s.dark_override = Some(true); }),
    ("quiet", |s| { prefs::scene(s, prefs::Page::Agents, true); s.scene_prefs = false; s.snap = Snapshot::default(); }),
    ("question", |s| {
        s.snap = demo(true);
        s.snap.approvals.truncate(1);
        let a = &mut s.snap.approvals[0];
        a.tool_name = "AskUserQuestion".into();
        a.risk = tower_core::model::Risk::Normal;
        a.tool_input = serde_json::json!({ "questions": [
            { "question": "Which database should the new service use?", "options": [
                { "label": "Postgres (Recommended)", "description": "Already running for the main app, so nothing new to operate" },
                { "label": "SQLite", "description": "One file, no server" } ] },
            { "question": "What should I add now?", "multiSelect": true, "options": [
                { "label": "Migrations", "description": "" }, { "label": "Seed data", "description": "" }, { "label": "Tests", "description": "" } ] },
        ]});
        let id = a.id;
        s.picks = [(id, 0, 0), (id, 1, 0), (id, 1, 2)].into();
        s.focus = true;
        s.dark_override = Some(true);
    }),
    ("compact", |s| { s.snap = demo(true); s.focus = true; s.dark_override = Some(true); }),
    ("deny-reason", |s| {
        s.snap = demo(true);
        s.focus = true;
        s.dark_override = Some(true);
        s.deny_draft = Some((s.snap.approvals[0].id, TextEdit::new("use pnpm, not npm")));
    }),
    ("history", |s| { s.snap = demo(false); s.tab = Tab::History; s.dark_override = Some(true); }),
    ("history-empty", |s| { s.snap = Snapshot::default(); s.tab = Tab::History; s.dark_override = Some(true); }),
    ("history-light", |s| { s.snap = demo(false); s.tab = Tab::History; s.dark_override = Some(false); }),
    ("settings-general", |s| prefs::scene(s, prefs::Page::General, true)),
    ("settings-requests", |s| prefs::scene(s, prefs::Page::Requests, true)),
    ("settings-agents", |s| prefs::scene(s, prefs::Page::Agents, true)),
    ("settings-devices", |s| prefs::scene(s, prefs::Page::Devices, true)),
    ("setup-codex", |s| prefs::scene_untrusted(s, false)),
    ("setup-codex-panel", |s| prefs::scene_untrusted(s, true)),
    ("setup-tailscale", |s| prefs::scene_tailnet(s, Tailnet::Missing)),
    ("setup-tailscale-off", |s| prefs::scene_tailnet(s, Tailnet::Off)),
    ("setup-share", |s| prefs::scene_tailnet(s, Tailnet::Unshared)),
    ("setup-public", |s| prefs::scene_tailnet(s, Tailnet::Public)),
    ("phone-cut-off", |s| { prefs::scene_tailnet(s, Tailnet::Off); s.scene_prefs = false; s.snap = demo(false); }),
    ("settings-shortcuts", |s| prefs::scene(s, prefs::Page::Shortcuts, true)),
    ("settings-about", |s| prefs::scene(s, prefs::Page::About, true)),
    ("settings-agents-all", |s| { prefs::scene(s, prefs::Page::Agents, true); s.prefs.all_agents = true; }),
    ("settings-agents-light", |s| prefs::scene(s, prefs::Page::Agents, false)),
    ("settings-light", |s| prefs::scene(s, prefs::Page::Requests, false)),
];

pub fn demo(with_approvals: bool) -> Snapshot {
    let now = Utc::now();
    let session = |key: &str, agent, project: &str, state, tool: Option<&str>, secs| Session {
        key: key.into(), agent, session_id: key.into(), cwd: Some(format!("~/code/{project}")),
        project: project.into(), state, last_tool: tool.map(Into::into), last_message: None,
        started_at: now - Duration::seconds(secs + 600), updated_at: now - Duration::seconds(secs),
    };
    let approval = |key: &str, project: &str, agent, tool: &str, summary: &str, secs| Approval {
        id: uuid::Uuid::new_v4(), session_key: key.into(), agent, project: project.into(),
        tool_name: tool.into(), summary: summary.into(), tool_input: serde_json::Value::Null,
        created_at: now - Duration::seconds(secs), suggestions: Vec::new(), always_label: None,
        risk: tower_core::model::classify_risk(summary),
    };
    let done = |a: Approval, outcome, mins| HistoryEntry { approval: a, outcome, closed_at: now - Duration::minutes(mins), answered_by: None };
    let mut snap = Snapshot {
        rev: 0,
        policy_mode: tower_core::PolicyMode::Guardrail,
        sessions: vec![
            session("a", Agent::ClaudeCode, "docs-site", SessionState::Working, Some("Read"), 3),
            session("b", Agent::ClaudeCode, "mini-erp", SessionState::WaitingForInput, Some("Edit"), 300),
            session("c", Agent::Codex, "etl-jobs", SessionState::Done, None, 5400),
        ],
        approvals: vec![],
        history: std::sync::Arc::new(vec![
            done(approval("a", "docs-site", Agent::ClaudeCode, "Bash", "pnpm build && pnpm test", 0), Outcome::Allowed, 2),
            done(approval("b", "mini-erp", Agent::ClaudeCode, "Bash", "git push --force origin main", 0), Outcome::Denied, 14),
            done(approval("c", "etl-jobs", Agent::Codex, "apply_patch", "migrations/0042_add_index.sql", 0), Outcome::Allowed, 38),
            done(approval("b", "mini-erp", Agent::ClaudeCode, "WebFetch", "https://docs.rs/sqlx/latest", 0), Outcome::Asked, 65),
            done(approval("a", "docs-site", Agent::ClaudeCode, "Bash", "rm -rf .next", 0), Outcome::TimedOut, 180),
            done(approval("c", "etl-jobs", Agent::Codex, "shell", "cargo run --release -- backfill", 0), Outcome::Allowed, 60 * 26),
        ]),
    };
    if let Some(h) = std::sync::Arc::make_mut(&mut snap.history).first_mut() {
        h.answered_by = Some(tower_core::DeviceRef { id: uuid::Uuid::new_v4(), name: "iPhone".into() });
    }
    snap.sessions[1].last_message = Some("Added the index and ran the tests, all passing.\n\nWant me to open a pull request for it?".into());
    if with_approvals {
        snap.sessions.insert(0, session("d", Agent::ClaudeCode, "saas-web", SessionState::NeedsApproval, Some("Bash"), 12));
        snap.sessions.insert(1, session("e", Agent::Codex, "api", SessionState::NeedsApproval, Some("apply_patch"), 45));
        snap.approvals = vec![
            Approval {
                suggestions: vec![serde_json::json!({
                    "type": "addRules", "behavior": "allow", "destination": "localSettings",
                    "rules": [{ "toolName": "Bash", "ruleContent": "npm ci" }]
                })],
                always_label: Some("Bash(npm ci) in this project".into()),
                tool_input: serde_json::json!({ "command": "rm -rf node_modules && npm ci", "description": "Reinstall dependencies from the lockfile", "run_in_background": true }),
                ..approval("d", "saas-web", Agent::ClaudeCode, "Bash", "rm -rf node_modules && npm ci", 12)
            },
            approval("e", "api", Agent::Codex, "apply_patch", "*** Begin Patch — src/auth/session.rs: rotate refresh tokens on every use", 45),
        ];
    }
    snap
}
