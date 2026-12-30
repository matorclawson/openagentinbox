//! What a tmux pane shows, read the way the Go adapter reads it: the notice is typed only into an input
//! box that is recognized whole and found empty, and Enter is pressed only while that box holds the
//! notice and nothing else. This file is the reading of a screen; typing comes after it.
//!
//! The Go adapter uses regular expressions. There is no regex crate here, so each is a small matcher
//! with the same meaning.
#![allow(dead_code)]

pub const NOTICE_PREFIX: &str = "[mail] ";

/// One line of a screen: its text, and the same text without whatever is drawn faint, which is how
/// harnesses draw a suggestion at an empty prompt.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneLine {
    pub text: String,
    pub solid: String,
}

impl PaneLine {
    pub fn blank(&self) -> bool {
        self.text.trim_matches(char::is_whitespace).is_empty()
    }
}

/// The leftmost of several literal alternatives, the first listed among those at one place.
fn find_any<'a>(s: &str, any: &[&'a str]) -> Option<&'a str> {
    let mut best: Option<(usize, &'a str)> = None;
    for &a in any {
        if let Some(at) = s.find(a) {
            if best.is_none_or(|(b, _)| at < b) {
                best = Some((at, a));
            }
        }
    }
    best.map(|(_, a)| a)
}

fn blocked(foot: &str) -> Option<&'static str> {
    find_any(foot, &["Please run /login", "reached its time limit"])
}

fn busy(foot: &str) -> Option<&'static str> {
    find_any(
        foot,
        &[
            "esc to interrupt",
            "Working (",
            "Do you want to",
            "❯ 1. ",
            "[y/n]",
            "Allow once",
            "Allow always",
            "Always allow",
        ],
    )
}

pub fn working(foot: &str) -> bool {
    let tail = last_two(foot);
    find_any(foot, &["esc to interrupt", "Working ("]).is_some()
        || tail.contains("esc to cancel") && !tail.contains("Navigate")
}

/// The end of a foot, where agy keeps its status line and a menu's keys.
fn last_two(foot: &str) -> &str {
    match foot.rmatch_indices('\n').nth(1) {
        Some((at, _)) => &foot[at + 1..],
        None => foot,
    }
}

/// Go's `\s`: tab, newline, form feed, carriage return, space.
fn re_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' ')
}

/// Go's `\p{Zs}`.
fn space_separator(c: char) -> bool {
    matches!(
        c,
        ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// `^\s*[❯›](?:[\s\p{Zs}](.*))?$`: the text after a prompt sign and the one space that follows it,
/// if the line is a prompt line. The sign alone gives an empty text.
pub fn prompt_text(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches(re_space);
    let rest = rest.strip_prefix(['❯', '›'])?;
    let mut chars = rest.chars();
    match chars.next() {
        None => Some(""),
        Some(c) if re_space(c) || space_separator(c) => {
            let after = chars.as_str();
            // `.` does not match a line break.
            (!after.contains('\n')).then_some(after)
        }
        Some(_) => None,
    }
}

/// `^>(?:[\s\p{Zs}](.*))?$`: agy's prompt sign, from the first column.
fn agy_text(line: &str) -> Option<&str> {
    let mut chars = line.strip_prefix('>')?.chars();
    match chars.next() {
        None => Some(""),
        Some(c) if re_space(c) || space_separator(c) => Some(chars.as_str()),
        Some(_) => None,
    }
}

/// A line of output may start as agy's prompt does, so it counts only under a rule.
fn agy_prompt(lines: &[PaneLine], i: usize) -> bool {
    i > 0
        && agy_text(&lines[i].text).is_some()
        && rule(lines[i - 1].text.trim_end_matches(char::is_whitespace))
}

/// `^\s*[─━]{10,}`: a line that could be taken for the edge of a boxed editor.
fn rule_like(line: &str) -> bool {
    line.trim_start_matches(re_space)
        .chars()
        .take_while(|c| matches!(c, '─' | '━'))
        .count()
        >= 10
}

/// `^[─━]{10,}$`: a plain rule from the first column.
fn rule(line: &str) -> bool {
    line.chars().count() >= 10 && line.chars().all(|c| matches!(c, '─' | '━'))
}

/// A captured line with its colour and weight changes read: what is drawn faint is not in `solid`.
pub fn read_line(captured: &str) -> PaneLine {
    let (mut text, mut solid) = (String::new(), String::new());
    let mut faint = false;
    let mut add = |part: &str, faint: bool| {
        text.push_str(part);
        if !faint {
            solid.push_str(part);
        }
    };
    let b = captured.as_bytes();
    let (mut at, mut i) = (0, 0);
    while i < b.len() {
        // ESC [ digits, ';' or ':' , then m
        if b[i] == 0x1b && b.get(i + 1) == Some(&b'[') {
            let mut j = i + 2;
            while j < b.len() && (b[j].is_ascii_digit() || b[j] == b';' || b[j] == b':') {
                j += 1;
            }
            if b.get(j) == Some(&b'm') {
                add(&captured[at..i], faint);
                let params = &captured[i + 2..j];
                let codes: Vec<&str> = params.split(';').collect();
                let mut k = 0;
                while k < codes.len() {
                    match codes[k] {
                        "" | "0" | "22" => faint = false,
                        "2" => faint = true,
                        // An extended colour: its own numbers are not weights.
                        "38" | "48" | "58" => {
                            if codes.get(k + 1) == Some(&"5") {
                                k += 2;
                            } else if codes.get(k + 1) == Some(&"2") {
                                k += 4;
                            }
                        }
                        _ => {}
                    }
                    k += 1;
                }
                at = j + 1;
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    add(&captured[at..], faint);
    PaneLine { text, solid }
}

/// The lower part of a pane: blank lines included, without those below the last line that holds
/// anything, at most 40 lines.
pub fn screen(captured: &str) -> Vec<PaneLine> {
    screen_from(captured).1
}

/// `screen`, and the pane row of its first line, counted from the top as tmux counts the cursor's.
fn screen_from(captured: &str) -> (usize, Vec<PaneLine>) {
    let mut lines: Vec<PaneLine> = captured.split('\n').map(read_line).collect();
    while lines.last().is_some_and(PaneLine::blank) {
        lines.pop();
    }
    let from = lines.len().saturating_sub(40);
    (from, lines.split_off(from))
}

/// The text of the last few lines that hold anything, where a harness says what it is doing.
pub fn foot(lines: &[PaneLine]) -> String {
    let mut last: Vec<&str> = lines
        .iter()
        .rev()
        .filter(|l| !l.blank())
        .take(6)
        .map(|l| l.text.as_str())
        .collect();
    last.reverse();
    last.join("\n")
}

/// The last line that begins with a prompt sign.
pub fn prompt_row(lines: &[PaneLine]) -> Option<usize> {
    (0..lines.len())
        .rev()
        .find(|&i| prompt_text(&lines[i].text).is_some() || agy_prompt(lines, i))
}

/// Every row of the input box that the last prompt line opens. Two shapes are known: the box between
/// rules of Claude Code and agy, and Codex's. Anything else, and anything that could be read two ways, is not recognized, because
/// the end of what a person has typed cannot then be told.
pub fn editor(lines: &[PaneLine]) -> Option<&[PaneLine]> {
    let i = prompt_row(lines)?;
    // Both draw the sign in the first column and indent what continues below it.
    if i < 1 || lines[i].text.starts_with(char::is_whitespace) {
        return None;
    }
    if lines[i].text.starts_with('❯') || agy_prompt(lines, i) {
        // A box between two plain rules of one length. Only one line below the prompt may look like
        // a rule at all: with another, one of them was typed.
        let above = lines[i - 1].text.trim_end_matches(char::is_whitespace);
        let mut end = None;
        for (j, line) in lines.iter().enumerate().skip(i + 1) {
            if rule_like(&line.text) {
                if end.is_some() {
                    return None;
                }
                end = Some(j);
            }
        }
        let end = end?;
        if !rule(above)
            || lines.len() - end - 1 > 4
            || lines[end].text.trim_end_matches(char::is_whitespace) != above
        {
            return None;
        }
        return Some(&lines[i..end]);
    }
    // Rows from a blank line to the next one, then a footer of a few indented lines that ends the
    // screen. A blank row typed into the box breaks that shape.
    if !lines[i - 1].blank() {
        return None;
    }
    for j in i + 1..lines.len() {
        if !lines[j].blank() {
            continue;
        }
        let footer = &lines[j + 1..];
        if footer.is_empty() || footer.len() > 3 {
            return None;
        }
        if footer
            .iter()
            .any(|l| l.blank() || !l.text.starts_with("  "))
        {
            return None;
        }
        return Some(&lines[i..j]);
    }
    None
}

/// What the input box holds.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Input {
    /// No input box recognized.
    NoPrompt,
    /// Nothing, or only a faint suggestion.
    Empty,
    /// This notice and nothing else, whatever its count.
    OurNotice,
    /// Anything else: someone's words.
    OtherText,
}

/// `^\[mail\][0-9]+\+?new:` at the start becomes `[mail]new:`, so that a count does not tell one
/// notice from the next.
fn without_count(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("[mail]") {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            let rest = &rest[digits..];
            let rest = rest.strip_prefix('+').unwrap_or(rest);
            if let Some(tail) = rest.strip_prefix("new:") {
                return format!("[mail]new:{tail}");
            }
        }
    }
    s.to_string()
}

fn squeeze(s: &str) -> String {
    without_count(&s.chars().filter(|c| !c.is_whitespace()).collect::<String>())
}

/// Reads the whole input box. Every row of it counts.
pub fn input(lines: &[PaneLine], notice: &str) -> Input {
    let Some(rows) = editor(lines) else {
        return Input::NoPrompt;
    };
    let agy = rows[0].text.starts_with('>');
    // A line agy holds for later sits above the box. It is the operator's.
    if agy && prompt_row(lines).is_some_and(|i| i > 1 && lines[i - 2].text.starts_with("▸ ")) {
        return Input::OtherText;
    }
    let mut typed = String::new();
    match prompt_text(&rows[0].solid).or_else(|| agy_text(&rows[0].solid)) {
        Some(t) => typed.push_str(t),
        None => typed.push_str(&rows[0].solid),
    }
    for row in &rows[1..] {
        // An empty row below the prompt is a line someone added.
        if row.blank() {
            return Input::OtherText;
        }
        typed.push_str(&row.solid);
    }
    let typed = squeeze(&typed);
    if typed.is_empty() {
        // An empty agy box is typed into only while its status line says it is idle.
        if agy && !last_two(&foot(lines)).contains("? for shortcuts") {
            return Input::NoPrompt;
        }
        Input::Empty
    } else if typed == squeeze(notice) {
        Input::OurNotice
    } else {
        Input::OtherText
    }
}

/// Why a screen cannot be typed into or have Enter pressed on it now: the reason and a fixed marker.
pub fn refused(lines: &[PaneLine]) -> Option<(&'static str, &'static str)> {
    let f = foot(lines);
    if let Some(m) = blocked(&f) {
        return Some(("blocked", m));
    }
    busy(&f)
        .or_else(|| find_any(last_two(&f), &["esc to cancel", "↑/↓ Navigate"]))
        .map(|m| ("busy", m))
}

/// Whether the last prompt line still begins with a notice.
pub fn holds_notice(lines: &[PaneLine]) -> bool {
    let Some(i) = prompt_row(lines) else {
        return false;
    };
    let text = prompt_text(&lines[i].text)
        .or_else(|| agy_text(&lines[i].text))
        .unwrap_or("");
    text.trim_matches(char::is_whitespace)
        .starts_with(NOTICE_PREFIX.trim())
}

/// The line typed for a notice: the prefix, and the notice on one line.
pub fn notice_line(notice: &str) -> String {
    format!(
        "{NOTICE_PREFIX}{}",
        notice.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

/// Why a wake was not made: the refusal reason the listener reports, and a fixed marker.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub reason: &'static str,
    pub detail: &'static str,
}

/// What to do first, from the screen: type the line, or only press Enter for a notice that is still
/// waiting in the input (it is never typed twice).
#[derive(Debug, PartialEq)]
pub enum First {
    Type,
    PressOnly,
}

pub fn before_typing(lines: &[PaneLine], line: &str) -> std::result::Result<First, Refusal> {
    if let Some((reason, detail)) = refused(lines) {
        return Err(Refusal { reason, detail });
    }
    match input(lines, line) {
        Input::NoPrompt => Err(Refusal {
            reason: "busy",
            detail: "no input box recognized",
        }),
        Input::OtherText => Err(Refusal {
            reason: "busy",
            detail: "text at the prompt",
        }),
        Input::OurNotice => Ok(First::PressOnly),
        Input::Empty => Ok(First::Type),
    }
}

/// Whether Enter may be pressed: the box holds the notice and nothing else, and nothing has come up
/// on the screen since.
pub fn may_press(lines: &[PaneLine], line: &str) -> bool {
    refused(lines).is_none() && input(lines, line) == Input::OurNotice
}

/// What the screen says after Enter.
#[derive(Debug, PartialEq)]
pub enum After {
    /// The harness took it.
    Taken,
    /// The notice is still in the input and nothing is wrong: press again after the next wait.
    StillWaiting,
    /// It was not submitted, for this fixed reason.
    NotSubmitted(&'static str),
}

pub fn after_enter(lines: &[PaneLine], line: &str) -> After {
    if working(&foot(lines)) {
        return After::Taken;
    }
    if input(lines, line) == Input::OurNotice {
        return match refused(lines) {
            Some(_) => After::NotSubmitted("typed, then the screen refused"),
            None => After::StillWaiting,
        };
    }
    // A notice still on the prompt line with more around it is theirs to send; otherwise it was taken.
    if holds_notice(lines) {
        After::NotSubmitted("text added after the notice")
    } else {
        After::Taken
    }
}

/// Where the cursor is and how wide the pane is.
#[derive(Clone, Copy)]
struct Geometry {
    column: usize,
    row: usize,
    width: usize,
}

fn columns(s: &str) -> usize {
    s.chars().count()
}

/// Whether the box holds this notice and not one character more or less. Capture trims the end of
/// every row, so whitespace a person adds after the notice shows only as the cursor sitting past the
/// last character: a box whose cursor is anywhere else is not ours to erase. A row break is trusted
/// only where the row is as wide as the pane lets it be. `from` is the pane row of `lines[0]`.
fn only_notice(from: usize, lines: &[PaneLine], notice: &str, cursor: Geometry) -> bool {
    let (Some(first), Some(rows)) = (prompt_row(lines), editor(lines)) else {
        return false;
    };
    let mut rest = notice;
    for (i, row) in rows.iter().enumerate() {
        let text = if i == 0 {
            match prompt_text(&row.solid).or_else(|| agy_text(&row.solid)) {
                Some(t) => t,
                None => return false,
            }
        } else {
            // The indent of a continuation row is the harness's own.
            row.solid.trim_start_matches(' ')
        };
        let part = text.trim_end_matches(char::is_whitespace);
        let Some(after) = rest.strip_prefix(part).filter(|_| !part.is_empty()) else {
            return false;
        };
        rest = after;
        let width = columns(row.text.trim_end_matches(char::is_whitespace));
        if i == rows.len() - 1 {
            // The notice ends here, and the cursor sits right after it, on this row and not just in
            // the same column of an earlier one.
            return rest.is_empty() && cursor.row == from + first + i && cursor.column == width;
        }
        // A break inside the notice swallows at most one space, and only where the next word or
        // character no longer fits on this row.
        if let Some(next) = rest.strip_prefix(' ') {
            rest = next;
            let word = next.split(' ').next().unwrap_or("");
            if width + 1 + columns(word) <= cursor.width {
                return false;
            }
        } else if width < cursor.width {
            return false;
        }
        if rest.is_empty() {
            return false;
        }
    }
    false
}

// ---- The wake: tmux commands, and the order in which the decisions above are used. ----

use crate::Result;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A wake that did not reach the harness, by one of the closed set of reasons the listener reports:
/// no-session, busy, blocked, not-submitted.
#[derive(Debug)]
pub struct WakeRefusal(pub &'static str);

impl std::fmt::Display for WakeRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "wake refused: {}", self.0)
    }
}

impl std::error::Error for WakeRefusal {}

/// A tmux command that did not answer in time.
#[derive(Debug)]
pub struct Timeout;

impl std::fmt::Display for Timeout {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("tmux did not answer in time")
    }
}

impl std::error::Error for Timeout {}

/// How long one tmux command may take.
const TMUX_LIMIT: Duration = Duration::from_secs(5);

/// How long the adapter waits between typing and Enter, and then between looks at whether the line
/// was taken.
pub struct Timing {
    pub type_pause: Duration,
    pub submit_checks: Vec<Duration>,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            type_pause: Duration::from_millis(1500),
            submit_checks: [1, 2, 4, 8].map(Duration::from_secs).to_vec(),
        }
    }
}

pub struct Tmux {
    pub binary: String,
    pub socket: String,
}

impl Tmux {
    fn run(&self, args: &[&str]) -> Result<String> {
        // -u: a service has no locale, and without it tmux replaces the prompt signs.
        let mut child = Command::new(&self.binary)
            .args(["-u", "-S", &self.socket])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut out = child.stdout.take().ok_or("no output pipe")?;
        let reader = std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = out.read_to_end(&mut b);
            b
        });
        let end = Instant::now() + TMUX_LIMIT;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if Instant::now() >= end {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Box::new(Timeout));
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let text = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
        if status.success() {
            Ok(text)
        } else {
            Err(format!("tmux {}: {status}", args.first().copied().unwrap_or("")).into())
        }
    }

    fn capture(&self, pane: &str) -> Result<Vec<PaneLine>> {
        Ok(screen(&self.run(&[
            "capture-pane",
            "-p",
            "-e",
            "-t",
            pane,
        ])?))
    }

    /// The cursor's place and the pane's width, if tmux answers in a form that can be trusted.
    fn cursor(&self, pane: &str) -> Option<Geometry> {
        let out = self
            .run(&[
                "display-message",
                "-p",
                "-t",
                pane,
                "#{cursor_x} #{cursor_y} #{pane_width}",
            ])
            .ok()?;
        let mut fields = out.split_whitespace().map(|f| f.parse::<usize>().ok());
        let (column, row, width) = (fields.next()??, fields.next()??, fields.next()??);
        (fields.next().is_none() && width > 0).then_some(Geometry { column, row, width })
    }

    /// Takes back a notice that this wake typed and could not submit, pressing no key unless the box
    /// holds exactly that notice. Returns whether the notice may still be there: it may, unless a
    /// recognized box is seen empty. A person typing
    /// between the look and the keys can lose as many characters as are erased: tmux cannot do both
    /// at once.
    fn erase(&self, pane: &str, notice: &str, pause: Duration) -> bool {
        let Ok(captured) = self.run(&["capture-pane", "-p", "-e", "-t", pane]) else {
            return true;
        };
        let (from, lines) = screen_from(&captured);
        // Keys typed at a question or a login screen could answer it.
        let blocked = refused(&lines).is_some_and(|(reason, _)| reason == "blocked");
        let exact = !blocked
            && self
                .cursor(pane)
                .is_some_and(|c| only_notice(from, &lines, notice, c));
        if !exact {
            return input(&lines, notice) != Input::Empty;
        }
        // Backspaces rather than C-u, which leaves all but one row of a wrapped line.
        let count = columns(notice).to_string();
        if self
            .run(&["send-keys", "-t", pane, "-N", &count, "BSpace"])
            .is_err()
        {
            return true;
        }
        std::thread::sleep(pause);
        self.capture(pane)
            .map_or(true, |l| input(&l, notice) != Input::Empty)
    }

    /// Types the notice and presses Enter, looking at the screen again before every key. A notice still
    /// waiting in the input is only ever sent with Enter, never retyped. The detail is a fixed marker,
    /// never screen content. An abort ends the wake at its next step. However a wake that typed fails, aborted
    /// or not, its notice is not left waiting in the input; one that was there before may be someone
    /// else's.
    pub fn wake(
        &self,
        session: &str,
        notice: &str,
        timing: &Timing,
        abort: Option<&AtomicBool>,
    ) -> (String, Result<()>) {
        let mut typed = None;
        let (mut detail, outcome) = self.attempt(session, notice, timing, abort, &mut typed);
        if let (Err(_), Some(pane)) = (&outcome, typed) {
            if self.erase(&pane, &notice_line(notice), timing.type_pause) {
                detail.push_str(", notice may be left at the prompt");
            }
        }
        (detail, outcome)
    }

    /// One wake. `typed` is set to the pane once this wake has typed into it.
    fn attempt(
        &self,
        session: &str,
        notice: &str,
        timing: &Timing,
        abort: Option<&AtomicBool>,
        typed: &mut Option<String>,
    ) -> (String, Result<()>) {
        let refuse = |why: &'static str, detail: &str| -> (String, Result<()>) {
            (detail.to_string(), Err(Box::new(WakeRefusal(why))))
        };
        let aborted = || abort.is_some_and(|a| a.load(Ordering::SeqCst));
        let pause = |d: Duration| {
            let end = Instant::now() + d;
            while !aborted() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20).min(end - Instant::now()));
            }
        };
        let ended = |detail: String| -> (String, Result<()>) {
            (detail, Err("wake ended by the supervisor".into()))
        };
        // One pane for the whole wake, whichever pane becomes active meanwhile.
        let pane = match self.run(&[
            "display-message",
            "-p",
            "-t",
            &format!("={session}:"),
            "#{pane_id}",
        ]) {
            Ok(id) if id.trim().starts_with('%') => id.trim().to_string(),
            _ => return refuse("no-session", ""),
        };
        let Ok(mut lines) = self.capture(&pane) else {
            return refuse("no-session", "");
        };
        let line = notice_line(notice);
        let mut detail = String::new();
        match before_typing(&lines, &line) {
            Err(r) => return refuse(r.reason, r.detail),
            Ok(First::PressOnly) => detail = "an earlier notice was waiting in the input".into(),
            Ok(First::Type) => {
                *typed = Some(pane.clone());
                if let Err(e) = self.run(&["send-keys", "-t", &pane, "-l", "--", &line]) {
                    return ("typing failed".into(), Err(e));
                }
                pause(timing.type_pause);
                if aborted() {
                    return ended(detail);
                }
                lines = match self.capture(&pane) {
                    Ok(l) => l,
                    Err(e) => return ("screen unreadable before Enter".into(), Err(e)),
                };
            }
        }
        if !may_press(&lines, &line) {
            return refuse("not-submitted", "the screen changed before Enter");
        }
        for wait in &timing.submit_checks {
            if aborted() {
                return ended(detail);
            }
            if let Err(e) = self.run(&["send-keys", "-t", &pane, "Enter"]) {
                return ("Enter failed".into(), Err(e));
            }
            pause(*wait);
            if aborted() {
                return ended(detail);
            }
            lines = match self.capture(&pane) {
                Ok(l) => l,
                Err(e) => return ("screen unreadable after Enter".into(), Err(e)),
            };
            match after_enter(&lines, &line) {
                After::Taken => return (detail, Ok(())),
                After::StillWaiting => continue,
                After::NotSubmitted(why) => return refuse("not-submitted", why),
            }
        }
        refuse("not-submitted", "typed and not taken")
    }
}

/// Maps each session name to the sockets that have it, in order. A socket that does not answer in
/// time keeps what it listed before, so that a slow moment does not stop every listener; one that
/// answers with an error has no sessions.
pub fn sessions(
    binary: &str,
    sockets: &[String],
    last: &mut HashMap<String, Vec<String>>,
) -> HashMap<String, Vec<String>> {
    let mut found: HashMap<String, Vec<String>> = HashMap::new();
    for socket in sockets {
        let tmux = Tmux {
            binary: binary.into(),
            socket: socket.clone(),
        };
        let names: Vec<String> = match tmux.run(&["list-sessions", "-F", "#{session_name}"]) {
            Ok(out) => out.split_whitespace().map(String::from).collect(),
            Err(e) if e.downcast_ref::<Timeout>().is_some() => {
                last.get(socket).cloned().unwrap_or_default()
            }
            Err(_) => Vec::new(),
        };
        last.insert(socket.clone(), names.clone());
        for name in names {
            found.entry(name).or_default().push(socket.clone());
        }
    }
    found
}

/// Looks where tmux is usually installed as well as on PATH, because a service starts with a short
/// PATH. Empty when there is none.
pub fn find_tmux() -> String {
    use std::os::unix::fs::PermissionsExt;
    let executable = |p: &std::path::Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    let on_path = std::env::var_os("PATH").unwrap_or_default();
    let from_path = std::env::split_paths(&on_path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join("tmux"));
    let usual = [
        "/opt/homebrew/bin/tmux",
        "/usr/local/bin/tmux",
        "/usr/bin/tmux",
    ]
    .map(std::path::PathBuf::from);
    from_path
        .chain(usual)
        .find(|p| executable(p))
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The sockets in the directory where tmux puts this user's, sorted.
pub fn user_sockets() -> Vec<String> {
    use std::os::unix::fs::FileTypeExt;
    let base = std::env::var("TMUX_TMPDIR")
        .ok()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "/tmp".into());
    // SAFETY: geteuid has no preconditions.
    let dir = std::path::Path::new(&base).join(format!("tmux-{}", unsafe { libc::geteuid() }));
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| std::fs::symlink_metadata(e.path()).is_ok_and(|m| m.file_type().is_socket()))
        .map(|e| e.path().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<PaneLine> {
        screen(text)
    }

    const RULE: &str = "──────────────────────────────";

    fn claude(prompt: &str) -> String {
        format!("some output\n\n{RULE}\n{prompt}\n{RULE}\n  ? for shortcuts\n")
    }

    fn codex(prompt: &str) -> String {
        format!("some output\n\n{prompt}\n\n  gpt  100% left\n")
    }

    #[test]
    fn agy_is_typed_into_only_when_idle_and_empty() {
        let notice = "[mail] 1 new: x";
        let agy = |above: &str, prompt: &str, status: &str| {
            lines(&format!("{above}\n{RULE}\n{prompt}\n{RULE}\n{status}\n"))
        };
        let idle = |prompt: &str| agy("output", prompt, "? for shortcuts");
        assert_eq!(input(&idle("> "), notice), Input::Empty);
        assert_eq!(input(&idle("> half a sentence"), notice), Input::OtherText);
        assert_eq!(input(&idle("> [mail] 1 new: x"), notice), Input::OurNotice);
        assert_eq!(refused(&idle("> ")), None);
        assert_eq!(
            input(
                &agy("▸ run the tests after this", "> ", "? for shortcuts"),
                notice
            ),
            Input::OtherText
        );
        let running = agy("Running command...", "> ", "esc to cancel    auto · medium");
        assert_eq!(refused(&running), Some(("busy", "esc to cancel")));
        assert!(working(&foot(&running)));
        // Enter is pressed on the notice whatever the status line says, unless it says busy.
        assert!(may_press(
            &agy("output", "> [mail] 1 new: x", "auto"),
            notice
        ));
        assert_eq!(input(&agy("output", "> ", "auto"), notice), Input::NoPrompt);
        for menu in [
            "> 1. Yes, run command\n  4. No, cancel\n  ↑/↓ Navigate · tab Amend\nesc to cancel  auto\n",
            "Do you trust this project?\n> Yes, I trust this folder\n  No, exit\n  ↑/↓ Navigate · enter Confirm\n  auto\n",
        ] {
            assert!(refused(&lines(menu)).is_some(), "{menu}");
            assert_eq!(input(&lines(menu), notice), Input::NoPrompt);
        }
        // A quoted line of output is not a prompt.
        assert_eq!(input(&lines("output\n> quoted\n"), notice), Input::NoPrompt);
    }

    #[test]
    fn prompt_lines() {
        assert_eq!(prompt_text("❯"), Some(""));
        assert_eq!(prompt_text("❯ hi"), Some("hi"));
        assert_eq!(prompt_text("›\u{a0}hi"), Some("hi"));
        assert_eq!(prompt_text("  ❯ hi"), Some("hi"));
        assert_eq!(prompt_text("❯hi"), None);
        assert_eq!(prompt_text("x ❯"), None);
    }

    #[test]
    fn a_faint_suggestion_is_not_typed_text() {
        let l = read_line("❯ \u{1b}[2mtry something\u{1b}[0m");
        assert_eq!(l.text, "❯ try something");
        assert_eq!(l.solid, "❯ ");
        // An extended colour's numbers are not weights: 2 here is a blue component.
        let l = read_line("\u{1b}[38;2;0;0;2mx\u{1b}[0m");
        assert_eq!(l.solid, "x");
    }

    #[test]
    fn claude_box_empty_ours_and_theirs() {
        let notice = "[mail] 2 new: ~/.local/bin/zmsg inbox";
        assert_eq!(input(&lines(&claude("❯ ")), notice), Input::Empty);
        assert_eq!(input(&lines(&claude("❯")), notice), Input::Empty);
        assert_eq!(
            input(
                &lines(&claude("❯ [mail] 1 new: ~/.local/bin/zmsg inbox")),
                notice
            ),
            Input::OurNotice
        );
        assert_eq!(
            input(&lines(&claude("❯ half a sentence")), notice),
            Input::OtherText
        );
        assert_eq!(
            input(&lines(&claude("❯ \u{1b}[2mrun the tests\u{1b}[0m")), notice),
            Input::Empty
        );
    }

    #[test]
    fn codex_box() {
        let notice = "[mail] 1 new: x";
        assert_eq!(input(&lines(&codex("› ")), notice), Input::Empty);
        assert_eq!(
            input(&lines(&codex("› [mail] 1 new: x")), notice),
            Input::OurNotice
        );
        assert_eq!(input(&lines(&codex("› typed")), notice), Input::OtherText);
    }

    #[test]
    fn a_box_that_could_be_read_two_ways_is_not_recognized() {
        // A second rule-like line below the prompt: one of them was typed.
        let two = format!("out\n\n{RULE}\n❯ \n{RULE}\n{RULE}\n  ? for shortcuts\n");
        assert_eq!(input(&lines(&two), "n"), Input::NoPrompt);
        // Rules of different length.
        let uneven = format!(
            "out\n\n{RULE}\n❯ \n{}\n  ? for shortcuts\n",
            &RULE[..RULE.len() - 3]
        );
        assert_eq!(input(&lines(&uneven), "n"), Input::NoPrompt);
        // An empty row typed into a Codex box.
        let blank_row = "out\n\n› [mail] 1 new: x\n\n\n  gpt\n";
        assert_eq!(input(&lines(blank_row), "[mail] 1 new: x"), Input::NoPrompt);
        // An indented prompt sign.
        assert_eq!(
            input(&lines("out\n\n  › \n\n  gpt\n"), "n"),
            Input::NoPrompt
        );
        assert_eq!(input(&lines("no prompt here\n"), "n"), Input::NoPrompt);
    }

    #[test]
    fn the_count_does_not_make_another_notice() {
        assert_eq!(squeeze("[mail] 12+ new: a b"), squeeze("[mail] 3 new: a b"));
        assert_ne!(squeeze("[mail] 3 new: a b"), squeeze("[mail] 3 new: a c"));
    }

    #[test]
    fn refusals_read_the_foot_of_the_screen() {
        let blocked = lines("x\nPlease run /login\n");
        assert_eq!(refused(&blocked), Some(("blocked", "Please run /login")));
        let busy = lines("x\n✻ Working (3s · esc to interrupt)\n");
        assert_eq!(refused(&busy), Some(("busy", "Working (")));
        assert!(working(&foot(&busy)));
        assert_eq!(refused(&lines(&claude("❯ "))), None);
        // Only the last six lines with anything in them count.
        let old = format!("Please run /login\n{}", "line\n".repeat(7));
        assert_eq!(refused(&lines(&old)), None);
    }

    #[test]
    fn a_notice_left_on_the_prompt_line_is_seen() {
        assert!(holds_notice(&lines(&claude("❯ [mail] 1 new: x and more"))));
        assert!(!holds_notice(&lines(&claude("❯ "))));
        assert!(!holds_notice(&lines("nothing\n")));
    }

    // ---- The Go adapter's cases, on the screens they use. ----

    fn boxed(rows: &str) -> String {
        format!("output\n──────────────\n❯ {rows}\n──────────────\n  footer\n")
    }

    fn unboxed(rows: &str) -> String {
        format!("output\n\n› {rows}\n\n  model · folder\n  hints\n")
    }

    const LINE: &str = "[mail] 1 new: client inbox";

    #[test]
    fn go_cases_nothing_is_typed_into_a_pane_that_cannot_take_it() {
        let cases: Vec<(String, &str)> = vec![
            (
                format!("✻ Working (3s · esc to interrupt)\n{}", boxed("")),
                "busy",
            ),
            ("Do you want to proceed?\n❯ 1. Yes\n".into(), "busy"),
            (format!("Please run /login\n{}", boxed("")), "blocked"),
            (boxed("half a sentence"), "busy"),
            (unboxed("\x1b[2msuggested\x1b[0m typed"), "busy"),
            (unboxed("\x1b[7man entry in a menu\x1b[0m"), "busy"),
            (boxed("[mail] 1 new: client inbox and my own words"), "busy"),
            (boxed("[mail] a different line"), "busy"),
            (boxed("\n  words on the next row"), "busy"),
            (boxed("\n"), "busy"),
            (
                boxed("\x1b[2msuggested\x1b[0m\n  words on the next row"),
                "busy",
            ),
            (
                boxed("[mail] 1 new: client inbox\n  and a row of my own"),
                "busy",
            ),
            (boxed("\n  ────────────── and mine"), "busy"),
            (boxed("\n──────────────\n  and mine"), "busy"),
            (boxed("\n  ──────────────\n  and mine"), "busy"),
            (boxed("words\n  ──────────────\n  ❯ "), "busy"),
            ("──────────────\n❯ \n──────────── and mine\n".into(), "busy"),
            (
                "──────────────\n❯ \n────────────\n  footer\n".into(),
                "busy",
            ),
            ("───── name ─────\n❯ \n──────────────\n".into(), "busy"),
            ("──────────────\n  ❯ \n──────────────\n".into(), "busy"),
            (
                "──────────────\n❯ \n──────────────\n  a\n  b\n  c\n  d\n  e\n".into(),
                "busy",
            ),
            (unboxed("\n  words on the next row"), "busy"),
            (unboxed("\n\n  words after an empty row"), "busy"),
            (
                unboxed("[mail] 1 new: client inbox\n  and a row of my own"),
                "busy",
            ),
            ("$ a shell with no prompt sign\n".into(), "busy"),
            ("❯\n".into(), "busy"),
            ("──────────────\n❯\n".into(), "busy"),
            ("output\n\n›\n".into(), "busy"),
        ];
        for (text, reason) in cases {
            match before_typing(&screen(&text), LINE) {
                Err(r) => assert_eq!(r.reason, reason, "{text:?}"),
                Ok(first) => panic!("{text:?}: {first:?}"),
            }
        }
    }

    #[test]
    fn go_cases_an_empty_prompt_is_typed_at() {
        let cases = [
            boxed(""),
            boxed(" "),
            boxed("\x1b[2mTry this\x1b[0m"),
            boxed("\x1b[2ma suggestion long enough\x1b[0m\n  \x1b[2mto wrap\x1b[0m"),
            "──────────────\n\x1b[38;5;246m❯ \x1b[39m\n──────────────\n".to_string(),
            unboxed("\x1b[2mAsk for anything\x1b[0m"),
            format!("❯ [mail] 9 new: sent before\nanswered\n{}", boxed("")),
        ];
        for text in cases {
            assert_eq!(
                before_typing(&screen(&text), LINE),
                Ok(First::Type),
                "{text:?}"
            );
        }
    }

    #[test]
    fn go_cases_nothing_is_pressed_once_the_screen_has_changed() {
        let notice = |t: String| t.replace("NOTICE", LINE);
        let cases = [
            (
                "a question",
                format!("Do you want to proceed?\n{}", boxed("NOTICE")),
            ),
            ("a turn", format!("esc to interrupt\n{}", boxed("NOTICE"))),
            ("words after it", boxed("NOTICE and mine")),
            ("a row below it", boxed("NOTICE\n  and mine")),
            ("an empty row below", boxed("NOTICE\n")),
            (
                "a typed rule",
                boxed("NOTICE\n  ──────────────\n  and mine"),
            ),
            (
                "a typed edge",
                "──────────────\n❯ NOTICE\n──────────── and mine\n".to_string(),
            ),
            ("other words", boxed("mine")),
            ("no box any longer", "something else\n".to_string()),
        ];
        for (name, after) in cases {
            assert!(!may_press(&screen(&notice(after)), LINE), "{name}");
        }
        // And the screen the fake harness leaves after the typing is one Enter may be pressed on.
        assert!(may_press(&screen(&notice(boxed("NOTICE"))), LINE));
    }

    #[test]
    fn go_cases_the_notice_is_typed_once_and_then_only_enter_is_pressed() {
        assert_eq!(
            notice_line("2 new:\nclient inbox"),
            "[mail] 2 new: client inbox"
        );
        // Still waiting, wrapped by a narrow pane, with a newer count: only Enter.
        let wrapped = boxed("[mail] 2 new: cli\n  ent inbox");
        assert_eq!(
            before_typing(&screen(&wrapped), "[mail] 3 new: client inbox"),
            Ok(First::PressOnly)
        );
        // After Enter: taken when the harness works, still waiting when the notice stays.
        assert_eq!(
            after_enter(&screen(&format!("esc to interrupt\n{}", boxed(""))), LINE),
            After::Taken
        );
        assert_eq!(
            after_enter(&screen(&boxed(LINE)), LINE),
            After::StillWaiting
        );
        assert_eq!(after_enter(&screen(&boxed("")), LINE), After::Taken);
        assert_eq!(
            after_enter(&screen(&boxed(&format!("{LINE} and mine"))), LINE),
            After::NotSubmitted("text added after the notice")
        );
    }

    #[test]
    fn go_cases_the_whole_input_box_is_read() {
        let l = "[mail] 1 new: x";
        let cases: Vec<(String, Input)> = vec![
            (
                format!("❯ [mail] 1 new: x\nanswered\n{}", boxed("")),
                Input::Empty,
            ),
            (boxed(" [mail] 7 new: x"), Input::OurNotice),
            (unboxed("[mail] 100+ new: x"), Input::OurNotice),
            (boxed("half a sentence"), Input::OtherText),
            (boxed("[mail] 1 new: x\n──────────────"), Input::NoPrompt),
            (boxed("[mail] 1 new: x\n  and more"), Input::OtherText),
            ("nothing here".into(), Input::NoPrompt),
            ("❯ [mail] 1 new: x".into(), Input::NoPrompt),
            (unboxed("x\n\n  after an empty row"), Input::NoPrompt),
            ("output\n\n› \n\n  a\n  b\n  c\n  d".into(), Input::NoPrompt),
            ("output\n\n› \n\nnot a footer".into(), Input::NoPrompt),
        ];
        for (text, want) in cases {
            let read: Vec<PaneLine> = text
                .trim_end_matches('\n')
                .split('\n')
                .map(read_line)
                .collect();
            assert_eq!(input(&read, l), want, "{text:?}");
        }
    }

    // ---- The wake against a script that stands in for tmux, as the Go tests do. ----

    const FAKE_TMUX: &str = r#"#!/bin/sh
dir=$3
shift 3
case $1 in
list-sessions) cat "$dir/sessions" 2>/dev/null || exit 1 ;;
display-message)
	case $5 in
	*cursor_x*) if [ -e "$dir/cursor" ]; then cat "$dir/cursor"; else echo "$(cat "$dir/cursorx" 2>/dev/null || echo 0) $(awk '/^(❯|›)/{r=NR-1} END{print r+0}' "$dir/screen") 80"; fi ;;
	*) echo %0 ;;
	esac ;;
capture-pane) cat "$dir/screen" ;;
send-keys)
	if [ "$4" = -N ]; then
		echo "$5 $6" >> "$dir/erased"
		if [ ! -e "$dir/stuck" ]; then printf '──────────────\n❯ \n──────────────\n  footer\n' > "$dir/screen"; fi
	elif [ "$4" = -l ]; then
		printf '%s\n' "$6" >> "$dir/typed"
		printf '──────────────\n❯ %s\n──────────────\n  footer\n' "$6" > "$dir/screen"
		echo $((2 + ${#6})) > "$dir/cursorx"
		if [ -e "$dir/then" ]; then sed "s|NOTICE|$6|" "$dir/then" > "$dir/screen"; fi
	else
		echo "$4" >> "$dir/pressed"
		if [ -e "$dir/takes" ]; then printf 'esc to interrupt\n❯ \n' > "$dir/screen"; fi
	fi ;;
esac
"#;

    fn fake_pane(name: &str, screen: &str) -> (Tmux, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("oai-tmux-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, body) in [
            ("tmux", FAKE_TMUX),
            ("screen", screen),
            ("sessions", "one\n"),
        ] {
            std::fs::write(dir.join(file), body).unwrap();
            std::fs::set_permissions(dir.join(file), std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        (
            Tmux {
                binary: dir.join("tmux").to_string_lossy().into(),
                socket: dir.to_string_lossy().into(),
            },
            dir,
        )
    }

    fn quick() -> Timing {
        Timing {
            type_pause: Duration::from_millis(1),
            submit_checks: vec![Duration::from_millis(1); 2],
        }
    }

    fn file_lines(path: std::path::PathBuf) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    fn reason(outcome: &Result<()>) -> Option<&'static str> {
        outcome
            .as_ref()
            .err()?
            .downcast_ref::<WakeRefusal>()
            .map(|r| r.0)
    }

    #[test]
    fn wake_types_once_and_then_only_presses_enter() {
        let (pane, dir) = fake_pane("once", &boxed(""));
        let (_, outcome) = pane.wake("one", "2 new:\nclient inbox", &quick(), None);
        assert_eq!(reason(&outcome), Some("not-submitted"));
        assert_eq!(
            file_lines(dir.join("typed")),
            ["[mail] 2 new: client inbox"]
        );
        assert_eq!(file_lines(dir.join("pressed")).len(), 2);
        // The next try finds the notice still waiting, wrapped by a narrow pane, and the harness takes it.
        std::fs::write(dir.join("takes"), "").unwrap();
        std::fs::write(dir.join("screen"), boxed("[mail] 2 new: cli\n  ent inbox")).unwrap();
        let (_, outcome) = pane.wake("one", "3 new: client inbox", &quick(), None);
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(file_lines(dir.join("typed")).len(), 1);
        assert_eq!(file_lines(dir.join("pressed")).len(), 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_notice_typed_and_not_taken_is_erased_only_when_the_box_holds_exactly_it() {
        let notice = "[mail] 1 new: client inbox";
        let at = |s: &str| boxed("NOTICE").replace("NOTICE", s);
        let wrapped = boxed("[mail] 1 new: cli\n  ent inbox");
        let left = ", notice may be left at the prompt";
        let changed = "the screen changed before Enter";
        let taken = "typed and not taken";
        // name, screen after typing, cursor, detail, whether it is left, erases
        for (name, then, cursor, detail, stays, erased) in [
            ("never taken", None, None, taken, false, 1),
            (
                "a turn began",
                Some(format!("esc to interrupt\n{}", at("NOTICE"))),
                None,
                changed,
                false,
                1,
            ),
            (
                "wrapped",
                Some(wrapped.clone()),
                Some("11 3 19"),
                taken,
                false,
                1,
            ),
            (
                "cursor on an earlier row",
                Some(wrapped),
                Some("11 2 19"),
                taken,
                true,
                0,
            ),
            (
                "a space after it",
                Some(at("NOTICE ")),
                Some("29 2 80"),
                taken,
                true,
                0,
            ),
            (
                "words after it",
                Some(at("NOTICE and mine")),
                None,
                changed,
                true,
                0,
            ),
            (
                "a space inside it",
                Some(boxed("[mail] 1 new:  client inbox")),
                None,
                taken,
                true,
                0,
            ),
            (
                "a space taken out",
                Some(boxed("[mail] 1 new: clientinbox")),
                None,
                taken,
                true,
                0,
            ),
            (
                "another count",
                Some(boxed("[mail] 7 new: client inbox")),
                None,
                taken,
                true,
                0,
            ),
            (
                "a login screen",
                Some(format!("Please run /login\n{}", at("NOTICE"))),
                None,
                changed,
                true,
                0,
            ),
            (
                "an unrecognized screen",
                Some("output\n".into()),
                None,
                changed,
                true,
                0,
            ),
            (
                "a question instead",
                Some("Do you want to proceed?\n❯ 1. Yes\n".into()),
                None,
                changed,
                true,
                0,
            ),
        ] {
            let (pane, dir) = fake_pane(&format!("erase-{}", name.replace(' ', "-")), &boxed(""));
            if let Some(then) = then {
                std::fs::write(dir.join("then"), then).unwrap();
            }
            if let Some(cursor) = cursor {
                std::fs::write(dir.join("cursor"), cursor).unwrap();
            }
            let (got, outcome) = pane.wake("one", "1 new: client inbox", &quick(), None);
            let want = format!("{detail}{}", if stays { left } else { "" });
            assert_eq!(
                (got, reason(&outcome)),
                (want, Some("not-submitted")),
                "{name}"
            );
            assert_eq!(
                file_lines(dir.join("erased")),
                vec![format!("{} BSpace", notice.len()); erased],
                "{name}"
            );
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn a_wake_that_cannot_erase_says_so_and_an_aborted_one_still_erases() {
        let (pane, dir) = fake_pane("stuck", &boxed(""));
        std::fs::write(dir.join("stuck"), "").unwrap();
        let (detail, _) = pane.wake("one", "1 new: client inbox", &quick(), None);
        assert_eq!(
            detail,
            "typed and not taken, notice may be left at the prompt"
        );
        std::fs::remove_dir_all(dir).unwrap();

        let (pane, dir) = fake_pane("aborted", &boxed(""));
        let abort = AtomicBool::new(true);
        let (_, outcome) = pane.wake("one", "1 new: client inbox", &quick(), Some(&abort));
        assert!(outcome.is_err());
        assert_eq!(file_lines(dir.join("erased")).len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_notice_that_was_there_before_the_wake_is_not_erased() {
        let notice = "[mail] 1 new: client inbox";
        for (name, screen) in [
            ("kept-not-taken", boxed(notice)),
            ("kept-busy", format!("esc to interrupt\n{}", boxed(notice))),
            (
                "kept-blocked",
                format!("Please run /login\n{}", boxed(notice)),
            ),
        ] {
            let (pane, dir) = fake_pane(name, &screen);
            let (_, outcome) = pane.wake("one", "1 new: client inbox", &quick(), None);
            assert!(outcome.is_err(), "{name}");
            assert!(file_lines(dir.join("typed")).is_empty(), "{name}");
            assert!(file_lines(dir.join("erased")).is_empty(), "{name}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn wake_types_at_an_empty_prompt_and_nothing_into_a_busy_one() {
        let (pane, dir) = fake_pane("empty", &boxed("\x1b[2mTry this\x1b[0m"));
        std::fs::write(dir.join("takes"), "").unwrap();
        let (_, outcome) = pane.wake("one", "1 new: client inbox", &quick(), None);
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(file_lines(dir.join("typed")).len(), 1);
        assert_eq!(file_lines(dir.join("pressed")).len(), 1);
        let (pane, dir2) = fake_pane("busy", &boxed("half a sentence"));
        let (detail, outcome) = pane.wake("one", "1 new: client inbox", &quick(), None);
        assert_eq!(
            (detail.as_str(), reason(&outcome)),
            ("text at the prompt", Some("busy"))
        );
        assert!(!dir2.join("typed").exists() && !dir2.join("pressed").exists());
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(dir2).unwrap();
    }

    #[test]
    fn a_session_that_does_not_exist_is_no_session_and_sessions_are_listed_per_socket() {
        let (pane, dir) = fake_pane("none", &boxed(""));
        let mut last = HashMap::new();
        let found = sessions(
            &pane.binary,
            &[pane.socket.clone(), "/nonexistent/socket".into()],
            &mut last,
        );
        // The fake answers `one` on its own socket; the other path is not a directory, so its `cat` fails.
        assert_eq!(found["one"], std::slice::from_ref(&pane.socket));
        assert_eq!(found.len(), 1);
        let (_, outcome) = Tmux {
            binary: "/nonexistent/tmux".into(),
            socket: "x".into(),
        }
        .wake("one", "n", &quick(), None);
        assert!(outcome.is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
