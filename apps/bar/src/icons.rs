//! Line icons (16 pt grid, 1.25 pt strokes) drawn for Agent Tower.

use rune::Icon;

const fn i(name: &'static str, body: &'static str) -> Icon {
    Icon { name, view: 16.0, body }
}

pub static GEAR: Icon = i(
    "at-gear",
    r#"<path d="M12.95 6.79 L14.62 7.00 L14.62 9.00 L12.95 9.21 L12.71 9.95 L12.36 10.65 L13.39 11.98 L11.98 13.39 L10.65 12.36 L9.95 12.71 L9.21 12.95 L9.00 14.62 L7.00 14.62 L6.79 12.95 L6.05 12.71 L5.35 12.36 L4.02 13.39 L2.61 11.98 L3.64 10.65 L3.29 9.95 L3.05 9.21 L1.38 9.00 L1.38 7.00 L3.05 6.79 L3.29 6.05 L3.64 5.35 L2.61 4.02 L4.02 2.61 L5.35 3.64 L6.05 3.29 L6.79 3.05 L7.00 1.38 L9.00 1.38 L9.21 3.05 L9.95 3.29 L10.65 3.64 L11.98 2.61 L13.39 4.02 L12.36 5.35 L12.71 6.05Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round"/><circle cx="8" cy="8" r="2.1" stroke="currentColor" stroke-width="1.2"/>"#,
);

pub static BELL: Icon = i(
    "at-bell",
    r#"<path d="M4 6.5a4 4 0 0 1 8 0c0 3 1.25 4.5 1.25 4.5H2.75S4 9.5 4 6.5Z" stroke="currentColor" stroke-width="1.25" stroke-linejoin="round"/><path d="M6.5 13.25a1.6 1.6 0 0 0 3 0" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#,
);

pub static AGENTS: Icon = i(
    "at-agents",
    r#"<rect x="1.75" y="2.75" width="12.5" height="10.5" rx="2" stroke="currentColor" stroke-width="1.25"/><path d="M4.5 6.25 6.25 8 4.5 9.75M8 10h3.25" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static PHONE: Icon = i(
    "at-phone",
    r#"<rect x="4" y="1.5" width="8" height="13" rx="2" stroke="currentColor" stroke-width="1.25"/><path d="M7 12.25h2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
);

pub static KEYBOARD: Icon = i(
    "at-keyboard",
    r#"<rect x="1.25" y="3.75" width="13.5" height="8.5" rx="1.75" stroke="currentColor" stroke-width="1.25"/><path d="M4 6.5h.01M6.67 6.5h.01M9.33 6.5h.01M12 6.5h.01M5 9.5h6" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
);

pub static INFO: Icon = i(
    "at-info",
    r#"<circle cx="8" cy="8" r="6.25" stroke="currentColor" stroke-width="1.25"/><path d="M8 7.25v3.75" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/><circle cx="8" cy="5" r=".85" fill="currentColor"/>"#,
);

pub static CHECK: Icon = i(
    "at-check",
    r#"<path d="M3.5 8.25 6.5 11.25 12.5 4.75" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static CROSS: Icon = i(
    "at-cross",
    r#"<path d="M4.5 4.5l7 7M11.5 4.5l-7 7" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#,
);

pub static RETURN: Icon = i(
    "at-return",
    r#"<path d="M12.5 3.5v4a2 2 0 0 1-2 2H3.75M6.25 7 3.5 9.5 6.25 12" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

pub static CLOCK: Icon = i(
    "at-clock",
    r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.25"/><path d="M8 4.75V8l2.25 1.5" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#,
);

/// The app mark: an air-traffic-control tower (same shapes as `assets/tower-glyph.svg`).
pub static TOWER: Icon = i(
    "at-tower",
    r#"<path fill="currentColor" fill-rule="evenodd" d="M2.9 5.1H13.1L11.7 8.6H4.3Z M4.35 6H6L6.15 7.7H5Z M6.85 6H9.15L9.05 7.7H6.95Z M10 6H11.65L11 7.7H9.85Z"/><path fill="currentColor" d="M4.6 4.4 5.6 3H10.4L11.4 4.4Z"/><path d="M8 3V1.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><path fill="currentColor" d="M6.3 9.3H9.7L10.3 14.2H5.7Z"/><path d="M3.6 14.9H12.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
);
