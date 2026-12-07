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
    find_any(foot, &["esc to interrupt", "Working ("]).is_some()
}

/// Go's `\s`: tab, newline, form feed, carriage return, space.
fn re_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' ')
}

/// Go's `\p{Zs}`.
fn space_separator(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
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
    let mut lines: Vec<PaneLine> = captured.split('\n').map(read_line).collect();
    while lines.last().is_some_and(PaneLine::blank) {
        lines.pop();
    }
    let from = lines.len().saturating_sub(40);
    lines.split_off(from)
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
    lines.iter().rposition(|l| prompt_text(&l.text).is_some())
}

/// Every row of the input box that the last prompt line opens. Two shapes are known, those of Claude
/// Code and Codex. Anything else, and anything that could be read two ways, is not recognized, because
/// the end of what a person has typed cannot then be told.
pub fn editor(lines: &[PaneLine]) -> Option<&[PaneLine]> {
    let i = prompt_row(lines)?;
    // Both draw the sign in the first column and indent what continues below it.
    if i < 1 || lines[i].text.starts_with(char::is_whitespace) {
        return None;
    }
    if lines[i].text.starts_with('❯') {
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
        if !rule(above) || lines.len() - end - 1 > 4 || lines[end].text.trim_end_matches(char::is_whitespace) != above {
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
        if footer.iter().any(|l| l.blank() || !l.text.starts_with("  ")) {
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
    let mut typed = String::new();
    match prompt_text(&rows[0].solid) {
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
    busy(&f).map(|m| ("busy", m))
}

/// Whether the last prompt line still begins with a notice.
pub fn holds_notice(lines: &[PaneLine]) -> bool {
    let Some(i) = prompt_row(lines) else {
        return false;
    };
    let text = prompt_text(&lines[i].text).unwrap_or("");
    text.trim_matches(char::is_whitespace).starts_with(NOTICE_PREFIX.trim())
}

/// The line typed for a notice: the prefix, and the notice on one line.
pub fn notice_line(notice: &str) -> String {
    format!("{NOTICE_PREFIX}{}", notice.split_whitespace().collect::<Vec<_>>().join(" "))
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

pub fn before_typing(lines: &[PaneLine], line: &str) -> Result<First, Refusal> {
    if let Some((reason, detail)) = refused(lines) {
        return Err(Refusal { reason, detail });
    }
    match input(lines, line) {
        Input::NoPrompt => Err(Refusal { reason: "busy", detail: "no input box recognized" }),
        Input::OtherText => Err(Refusal { reason: "busy", detail: "text at the prompt" }),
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
        assert_eq!(input(&lines(&claude("❯ [mail] 1 new: ~/.local/bin/zmsg inbox")), notice), Input::OurNotice);
        assert_eq!(input(&lines(&claude("❯ half a sentence")), notice), Input::OtherText);
        assert_eq!(input(&lines(&claude("❯ \u{1b}[2mrun the tests\u{1b}[0m")), notice), Input::Empty);
    }

    #[test]
    fn codex_box() {
        let notice = "[mail] 1 new: x";
        assert_eq!(input(&lines(&codex("› ")), notice), Input::Empty);
        assert_eq!(input(&lines(&codex("› [mail] 1 new: x")), notice), Input::OurNotice);
        assert_eq!(input(&lines(&codex("› typed")), notice), Input::OtherText);
    }

    #[test]
    fn a_box_that_could_be_read_two_ways_is_not_recognized() {
        // A second rule-like line below the prompt: one of them was typed.
        let two = format!("out\n\n{RULE}\n❯ \n{RULE}\n{RULE}\n  ? for shortcuts\n");
        assert_eq!(input(&lines(&two), "n"), Input::NoPrompt);
        // Rules of different length.
        let uneven = format!("out\n\n{RULE}\n❯ \n{}\n  ? for shortcuts\n", &RULE[..RULE.len() - 3]);
        assert_eq!(input(&lines(&uneven), "n"), Input::NoPrompt);
        // An empty row typed into a Codex box.
        let blank_row = "out\n\n› [mail] 1 new: x\n\n\n  gpt\n";
        assert_eq!(input(&lines(blank_row), "[mail] 1 new: x"), Input::NoPrompt);
        // An indented prompt sign.
        assert_eq!(input(&lines("out\n\n  › \n\n  gpt\n"), "n"), Input::NoPrompt);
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
            (format!("✻ Working (3s · esc to interrupt)\n{}", boxed("")), "busy"),
            ("Do you want to proceed?\n❯ 1. Yes\n".into(), "busy"),
            (format!("Please run /login\n{}", boxed("")), "blocked"),
            (boxed("half a sentence"), "busy"),
            (unboxed("\x1b[2msuggested\x1b[0m typed"), "busy"),
            (unboxed("\x1b[7man entry in a menu\x1b[0m"), "busy"),
            (boxed("[mail] 1 new: client inbox and my own words"), "busy"),
            (boxed("[mail] a different line"), "busy"),
            (boxed("\n  words on the next row"), "busy"),
            (boxed("\n"), "busy"),
            (boxed("\x1b[2msuggested\x1b[0m\n  words on the next row"), "busy"),
            (boxed("[mail] 1 new: client inbox\n  and a row of my own"), "busy"),
            (boxed("\n  ────────────── and mine"), "busy"),
            (boxed("\n──────────────\n  and mine"), "busy"),
            (boxed("\n  ──────────────\n  and mine"), "busy"),
            (boxed("words\n  ──────────────\n  ❯ "), "busy"),
            ("──────────────\n❯ \n──────────── and mine\n".into(), "busy"),
            ("──────────────\n❯ \n────────────\n  footer\n".into(), "busy"),
            ("───── name ─────\n❯ \n──────────────\n".into(), "busy"),
            ("──────────────\n  ❯ \n──────────────\n".into(), "busy"),
            ("──────────────\n❯ \n──────────────\n  a\n  b\n  c\n  d\n  e\n".into(), "busy"),
            (unboxed("\n  words on the next row"), "busy"),
            (unboxed("\n\n  words after an empty row"), "busy"),
            (unboxed("[mail] 1 new: client inbox\n  and a row of my own"), "busy"),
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
            assert_eq!(before_typing(&screen(&text), LINE), Ok(First::Type), "{text:?}");
        }
    }

    #[test]
    fn go_cases_nothing_is_pressed_once_the_screen_has_changed() {
        let notice = |t: String| t.replace("NOTICE", LINE);
        let cases = [
            ("a question", format!("Do you want to proceed?\n{}", boxed("NOTICE"))),
            ("a turn", format!("esc to interrupt\n{}", boxed("NOTICE"))),
            ("words after it", boxed("NOTICE and mine")),
            ("a row below it", boxed("NOTICE\n  and mine")),
            ("an empty row below", boxed("NOTICE\n")),
            ("a typed rule", boxed("NOTICE\n  ──────────────\n  and mine")),
            ("a typed edge", "──────────────\n❯ NOTICE\n──────────── and mine\n".to_string()),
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
        assert_eq!(notice_line("2 new:\nclient inbox"), "[mail] 2 new: client inbox");
        // Still waiting, wrapped by a narrow pane, with a newer count: only Enter.
        let wrapped = boxed("[mail] 2 new: cli\n  ent inbox");
        assert_eq!(before_typing(&screen(&wrapped), "[mail] 3 new: client inbox"), Ok(First::PressOnly));
        // After Enter: taken when the harness works, still waiting when the notice stays.
        assert_eq!(after_enter(&screen(&format!("esc to interrupt\n{}", boxed(""))), LINE), After::Taken);
        assert_eq!(after_enter(&screen(&boxed(LINE)), LINE), After::StillWaiting);
        assert_eq!(after_enter(&screen(&boxed("")), LINE), After::Taken);
        assert_eq!(after_enter(&screen(&boxed(&format!("{LINE} and mine"))), LINE), After::NotSubmitted("text added after the notice"));
    }

    #[test]
    fn go_cases_the_whole_input_box_is_read() {
        let l = "[mail] 1 new: x";
        let cases: Vec<(String, Input)> = vec![
            (format!("❯ [mail] 1 new: x\nanswered\n{}", boxed("")), Input::Empty),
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
            let read: Vec<PaneLine> = text.trim_end_matches('\n').split('\n').map(read_line).collect();
            assert_eq!(input(&read, l), want, "{text:?}");
        }
    }
}
