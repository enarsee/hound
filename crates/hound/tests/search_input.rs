//! Editing the popup's query: cursor moves, deletes, Esc, and how the query
//! line shows the cursor.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use hound::hound_core::platform::Platform;
use hound::hound_core::search::Scope;
use hound::ui::line::{Edit, edit};
use hound::ui::render::query_line;
use hound::ui::{App, Effect, draw};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn k(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn alt(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::ALT)
}

fn ctrl_key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::CONTROL)
}

fn app(query: &str) -> App {
    let mut app = App::new(Scope::All, true);
    app.query = query.to_string();
    app
}

/// `text` with `|` at the cursor.
fn shown(app: &App) -> String {
    let at = app.query.len() - after_bytes(&app.query, app.cursor_back);
    format!("{}|{}", &app.query[..at], &app.query[at..])
}

fn after_bytes(s: &str, graphemes: usize) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    s.graphemes(true).rev().take(graphemes).map(str::len).sum()
}

/// Runs `op` on `text` with the cursor `back` graphemes from its end.
fn run(text: &str, back: usize, op: Edit) -> (String, usize, bool) {
    let (mut text, mut back) = (text.to_string(), back);
    let changed = edit(&mut text, &mut back, op);
    (text, back, changed)
}

#[test]
fn left_and_right_move_by_grapheme_and_stop_at_the_ends() {
    assert_eq!(run("ab", 0, Edit::Left), ("ab".into(), 1, false));
    assert_eq!(run("ab", 2, Edit::Left), ("ab".into(), 2, false));
    assert_eq!(run("ab", 1, Edit::Right), ("ab".into(), 0, false));
    assert_eq!(run("ab", 0, Edit::Right), ("ab".into(), 0, false));
    // e + combining acute is one grapheme.
    assert_eq!(
        run("ae\u{301}", 0, Edit::Left),
        ("ae\u{301}".into(), 1, false)
    );
}

#[test]
fn home_and_end() {
    assert_eq!(run("abc", 1, Edit::Home), ("abc".into(), 3, false));
    assert_eq!(run("abc", 2, Edit::End), ("abc".into(), 0, false));
}

#[test]
fn word_moves_skip_separators_then_the_word() {
    assert_eq!(run("fix the  alert", 0, Edit::WordLeft).1, 5);
    assert_eq!(run("fix the  alert", 5, Edit::WordLeft).1, 10);
    assert_eq!(run("fix the  alert", 10, Edit::WordLeft).1, 14);
    assert_eq!(run("fix the  alert", 14, Edit::WordLeft).1, 14);
    assert_eq!(run("fix the  alert", 14, Edit::WordRight).1, 11);
    assert_eq!(run("fix the  alert", 11, Edit::WordRight).1, 7);
    assert_eq!(run("fix the  alert", 7, Edit::WordRight).1, 0);
}

#[test]
fn inserts_go_in_at_the_cursor() {
    assert_eq!(run("ac", 1, Edit::Insert('b')), ("abc".into(), 1, true));
    assert_eq!(
        run("ad", 1, Edit::InsertStr("bc")),
        ("abcd".into(), 1, true)
    );
    assert_eq!(run("ad", 1, Edit::InsertStr("")), ("ad".into(), 1, false));
}

#[test]
fn backspace_and_delete_take_one_grapheme() {
    assert_eq!(run("abc", 1, Edit::Backspace), ("ac".into(), 1, true));
    assert_eq!(run("abc", 3, Edit::Backspace), ("abc".into(), 3, false));
    assert_eq!(run("abc", 1, Edit::Delete), ("ab".into(), 0, true));
    assert_eq!(run("abc", 0, Edit::Delete), ("abc".into(), 0, false));
    assert_eq!(run("ae\u{301}", 0, Edit::Backspace), ("a".into(), 0, true));
}

#[test]
fn word_and_line_deletes() {
    assert_eq!(
        run("fix the alert", 0, Edit::DeleteWordBack),
        ("fix the ".into(), 0, true)
    );
    assert_eq!(
        run("fix the alert", 5, Edit::DeleteWordBack),
        ("fix alert".into(), 5, true)
    );
    assert_eq!(
        run("fix the alert", 9, Edit::DeleteToStart),
        ("the alert".into(), 9, true)
    );
    assert_eq!(
        run("fix the alert", 6, Edit::DeleteToEnd),
        ("fix the".into(), 0, true)
    );
    assert_eq!(run("abc", 0, Edit::DeleteToEnd), ("abc".into(), 0, false));
    assert_eq!(run("abc", 3, Edit::DeleteToStart), ("abc".into(), 3, false));
}

#[test]
fn a_cursor_past_the_start_is_clamped() {
    // The query was replaced by a shorter one.
    assert_eq!(run("ab", 9, Edit::Insert('x')), ("xab".into(), 2, true));
}

#[test]
fn keys_move_the_cursor_and_typing_inserts_there() {
    let mut a = app("fix alert");
    assert_eq!(a.on_key(k(KeyCode::Left)), Effect::None);
    assert_eq!(shown(&a), "fix aler|t");
    a.on_key(alt(KeyCode::Char('b')));
    assert_eq!(shown(&a), "fix |alert");
    a.on_key(ctrl_key(KeyCode::Left));
    assert_eq!(shown(&a), "|fix alert");
    a.on_key(ctrl_key(KeyCode::Right));
    assert_eq!(shown(&a), "fix| alert");
    assert_eq!(a.on_key(k(KeyCode::Char('!'))), Effect::Requery);
    assert_eq!(shown(&a), "fix!| alert");
    a.on_key(ctrl('a'));
    assert_eq!(shown(&a), "|fix! alert");
    a.on_key(ctrl('f'));
    a.on_key(k(KeyCode::Right));
    assert_eq!(shown(&a), "fi|x! alert");
    a.on_key(ctrl('b'));
    assert_eq!(shown(&a), "f|ix! alert");
    a.on_key(k(KeyCode::End));
    assert_eq!(shown(&a), "fix! alert|");
    a.on_key(k(KeyCode::Home));
    assert_eq!(shown(&a), "|fix! alert");
    a.on_key(ctrl('e'));
    assert_eq!(shown(&a), "fix! alert|");
    a.on_key(alt(KeyCode::Left));
    a.on_key(alt(KeyCode::Char('f')));
    a.on_key(alt(KeyCode::Right));
    assert_eq!(shown(&a), "fix! alert|");
}

#[test]
fn keys_delete_around_the_cursor() {
    let mut a = app("fix the alert");
    a.on_key(alt(KeyCode::Char('b')));
    assert_eq!(a.on_key(k(KeyCode::Delete)), Effect::Requery);
    assert_eq!(shown(&a), "fix the |lert");
    assert_eq!(a.on_key(k(KeyCode::Backspace)), Effect::Requery);
    assert_eq!(shown(&a), "fix the|lert");
    assert_eq!(a.on_key(ctrl('w')), Effect::Requery);
    assert_eq!(shown(&a), "fix |lert");
    a.on_key(k(KeyCode::Char('a')));
    assert_eq!(a.on_key(alt(KeyCode::Backspace)), Effect::Requery);
    assert_eq!(shown(&a), "fix |lert");
    a.on_key(k(KeyCode::Char('b')));
    assert_eq!(a.on_key(ctrl_key(KeyCode::Backspace)), Effect::Requery);
    assert_eq!(shown(&a), "fix |lert");
    assert_eq!(a.on_key(ctrl('k')), Effect::Requery);
    assert_eq!(shown(&a), "fix |");
    a.on_key(k(KeyCode::Left));
    assert_eq!(a.on_key(ctrl('u')), Effect::Requery);
    assert_eq!(shown(&a), "| ");
    // Nothing to delete: no new search.
    assert_eq!(a.on_key(k(KeyCode::Backspace)), Effect::None);
}

#[test]
fn paste_goes_in_at_the_cursor() {
    let mut a = app("ad");
    a.on_key(k(KeyCode::Left));
    assert_eq!(a.on_paste("b\nc"), Effect::Requery);
    assert_eq!(shown(&a), "abc|d");
}

#[test]
fn esc_clears_a_query_then_closes() {
    let mut a = app("alert");
    a.on_key(k(KeyCode::Left));
    assert_eq!(a.on_key(k(KeyCode::Esc)), Effect::Requery);
    assert_eq!(shown(&a), "|");
    assert_eq!(a.on_key(k(KeyCode::Esc)), Effect::Close);
}

#[test]
fn ctrl_c_closes_even_with_a_query() {
    let mut a = app("alert");
    assert_eq!(a.on_key(ctrl('c')), Effect::Close);
}

#[test]
fn query_line_puts_the_cursor_inside_the_query() {
    assert_eq!(query_line("alert", 0, 20), (" > alert".into(), 8));
    assert_eq!(query_line("alert", 2, 20), (" > alert".into(), 6));
    assert_eq!(query_line("alert", 5, 20), (" > alert".into(), 3));
}

#[test]
fn a_long_query_scrolls_to_keep_the_cursor_visible() {
    let q = "abcdefghijklmnopqrstuvwxyz";
    // Room for 10 cells after " > ", plus the cursor cell: width 14.
    // At the end: the tail shows, as before.
    assert_eq!(query_line(q, 0, 14), (" > …rstuvwxyz".into(), 13));
    // At the start: the head shows.
    assert_eq!(query_line(q, 26, 14), (" > abcdefghi…".into(), 3));
    // In the middle: up to half the room shows what follows the cursor.
    assert_eq!(query_line(q, 13, 14), (" > …jklmnopq…".into(), 8));
}

/// Draws `app` on a `width` x `height` screen: its text and the cursor.
fn screen(app: &App, width: u16, height: u16) -> (String, (u16, u16)) {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| draw(f, app, 1_800_000_000)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    let text = buffer
        .content()
        .chunks(width as usize)
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n");
    let at = terminal.get_cursor_position().unwrap();
    (text, (at.x, at.y))
}

#[test]
fn the_drawn_cursor_sits_inside_the_query() {
    let mut a = app("alert");
    a.on_key(k(KeyCode::Left));
    a.on_key(k(KeyCode::Left));
    let (text, cursor) = screen(&a, 40, 10);
    assert!(text.lines().nth(1).unwrap().contains(" > alert"));
    // Border, " > ", then "ale": the cursor is on the "r".
    assert_eq!(cursor, (1 + 3 + 3, 1));
}

#[test]
fn a_tiny_screen_keeps_the_cursor_on_screen() {
    let mut a = app("alert");
    a.on_key(k(KeyCode::Home));
    let (_, cursor) = screen(&a, 3, 2);
    assert_eq!(cursor, (2, 0));
}

#[test]
fn the_footer_names_esc_clear_and_close() {
    let (text, _) = screen(&app(""), 60, 8);
    assert!(text.lines().last().unwrap().contains("esc clear/close"));
}

#[test]
fn esc_while_opening_closes_and_keeps_the_query() {
    let mut a = app("alert");
    a.begin_open();
    assert_eq!(a.on_key(k(KeyCode::Esc)), Effect::None);
    assert_eq!(a.query, "alert");
    assert!(a.status.is_some());
    assert_eq!(a.on_key(k(KeyCode::Esc)), Effect::Close);
}

#[test]
fn wide_characters_scroll_by_cells() {
    let q = "漢字テスト漢字テスト";
    // Two cells each: 20 cells, room for 10.
    assert_eq!(query_line(q, 0, 14), (" > …字テスト".into(), 12));
    assert_eq!(query_line(q, 5, 14), (" > …スト漢字…".into(), 8));
    assert_eq!(query_line(q, 10, 14), (" > 漢字テス…".into(), 3));
}

#[test]
fn windows_alt_word_moves_and_altgr_typing_at_the_cursor() {
    let mut a = App::new_on(Scope::All, true, Platform::Windows);
    a.query = "fix alert".to_string();
    assert_eq!(a.on_key(alt(KeyCode::Char('b'))), Effect::None);
    assert_eq!(shown(&a), "fix |alert");
    let altgr = KeyEvent::new(
        KeyCode::Char('@'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert_eq!(a.on_key(altgr), Effect::Requery);
    assert_eq!(shown(&a), "fix @|alert");
}

#[test]
fn unix_ctrl_alt_u_still_deletes_to_the_start() {
    let mut a = App::new_on(Scope::All, true, Platform::Unix);
    a.query = "fix alert".to_string();
    a.on_key(alt(KeyCode::Char('b')));
    let key = KeyEvent::new(
        KeyCode::Char('u'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert_eq!(a.on_key(key), Effect::Requery);
    assert_eq!(shown(&a), "|alert");
}

#[test]
fn moving_the_cursor_does_not_search_again() {
    let mut a = app("fix alert");
    for key in [
        k(KeyCode::Left),
        k(KeyCode::Right),
        k(KeyCode::Home),
        k(KeyCode::End),
        ctrl('a'),
        ctrl('e'),
        alt(KeyCode::Char('b')),
        ctrl_key(KeyCode::Right),
    ] {
        assert_eq!(a.on_key(key), Effect::None, "{key:?}");
    }
}
