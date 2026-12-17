use super::{Step, Wizard};
use ratatui_core::{
    layout::Rect,
    style::{Color, Modifier, Style},
    terminal::Frame,
    text::Line,
};
use unicode_segmentation::UnicodeSegmentation;

const HELP: &[&str] = &[
    "Choose by number. For multiple choices type 1,3 or all.",
    "Up/Down or Tab moves focus. Space marks a choice. Enter submits.",
    "At exclusions, 0 keeps all. Left or Shift-Tab goes back and discards approval.",
    "Page Up/Down scrolls. Home/End jumps. Resize preserves choices.",
    "In preview press r for independent review. Supply a signed receipt path.",
    "Confirm only with CLOSED then APPLY. Wrong confirmation cancels.",
    "Esc, Ctrl-C, Ctrl-D or empty Enter cancels. F1 closes help.",
];

fn safe(s: &str) -> String {
    let mut text = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}
fn wrap(s: &str, width: usize) -> Vec<String> {
    if s.is_ascii() {
        return s
            .as_bytes()
            .chunks(width)
            .map(|part| String::from_utf8_lossy(part).into_owned())
            .collect();
    }
    let mut out = vec![];
    let mut line = String::new();
    let mut used = 0;
    for g in s.graphemes(true) {
        let n = Line::raw(g).width();
        if used + n > width {
            out.push(std::mem::take(&mut line));
            used = 0;
        }
        line.push_str(g);
        used += n;
    }
    out.push(line);
    out
}

pub(super) fn draw(f: &mut Frame, w: &mut Wizard, color: bool) {
    let area = f.area();
    let width = usize::from(area.width);
    let height = area.height;
    let mut row = |y: u16, text: &str, highlight: bool| {
        let mut style = Style::default();
        if highlight {
            style = style.add_modifier(Modifier::BOLD);
            if color {
                style = style.fg(Color::Cyan);
            }
        }
        f.render_widget(
            Line::styled(safe(text), style),
            Rect::new(0, y, area.width, 1),
        );
    };
    if height < 6 || width < 16 {
        row(0, "Resize / Esc", true);
        return;
    }
    let p = &w.page;
    let mut content = vec![];
    let mut focus = 0;
    let mut focus_end = 0;
    let mut add =
        |s: &str, active| content.extend(wrap(&safe(s), width).into_iter().map(|l| (l, active)));
    if w.help {
        for s in HELP {
            add(s, false);
        }
    } else if !w.lines.is_empty() {
        for s in &w.lines {
            add(s, false);
        }
    } else {
        for (i, label) in p.choices.iter().enumerate() {
            let active = i == p.focus;
            let s = format!(
                "{} [{}] {}. {label}",
                if active { ">" } else { " " },
                if p.marked.contains(&i) { "x" } else { " " },
                i + 1
            );
            if active {
                focus = content.len();
            }
            content.extend(wrap(&safe(&s), width).into_iter().map(|l| (l, active)));
            if active {
                focus_end = content.len();
            }
        }
    }
    let rows = usize::from(height - 4);
    if !w.help && !p.choices.is_empty() && !w.manual_scroll {
        w.scroll = focus_end.saturating_sub(rows).min(focus);
    }
    w.scroll = w.scroll.min(content.len().saturating_sub(rows));
    row(0, if w.help { "Keyboard help" } else { p.title }, true);
    for (i, (s, active)) in content.iter().skip(w.scroll).take(rows).enumerate() {
        row(i as u16 + 1, s, *active);
    }
    let status = if w.help {
        "F1 close help".into()
    } else if !w.message.is_empty() {
        w.message.clone()
    } else if !p.choices.is_empty() {
        format!(
            "{} selected / {}",
            p.selection().map_or(0, |v| v.len()),
            if p.many { "1,3 or all" } else { "one number" }
        )
    } else {
        match p.step {
            Step::Preview if w.plan.is_some() => "r Review and sign independently".into(),
            Step::Preview => "Read only / Left back".into(),
            Step::Report => "v Verify / u Undo / l Remove layer".into(),
            Step::Closed => "CLOSED if app is closed".into(),
            Step::Confirm => "APPLY to write".into(),
            Step::Receipt => "Signed receipt path".into(),
            _ => "Enter submits / empty cancels".into(),
        }
    };
    row(height - 3, &status, true);
    if w.help || matches!(p.step, Step::Preview | Step::Report) {
        row(
            height - 2,
            &format!(
                "{}-{} of {} / PgUp PgDn",
                w.scroll + 1,
                (w.scroll + rows).min(content.len()),
                content.len()
            ),
            false,
        );
    } else {
        let input = safe(&p.input);
        let tail = wrap(&input, width - 3);
        row(
            height - 2,
            &format!("> {}_", tail.last().map_or("", String::as_str)),
            true,
        );
    }
    row(
        height - 1,
        if width < 32 {
            "Esc exit F1 help"
        } else {
            "Esc cancel  F1 help  Left back  Tab focus  Space mark  Enter submit"
        },
        false,
    );
}
