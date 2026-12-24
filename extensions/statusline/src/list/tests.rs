use super::*;
use pi_ext_sdk::style::{strip, visible_width};

fn screen(list: &SettingsList, width: usize) -> String {
    let lines = list.render(width);
    assert!(lines.iter().all(|line| visible_width(line) <= width));
    strip(&lines.join("\n"))
}

fn item(id: &str, values: &[&str]) -> SettingItem {
    SettingItem {
        id: id.into(),
        label: id.into(),
        values: values.iter().map(|v| v.to_string()).collect(),
        ..Default::default()
    }
}

#[test]
fn pages_show_the_selection_and_hidden_row_counts() {
    let mut list = SettingsList::new((1..=24).map(|n| item(&format!("Row {n}"), &[])).collect());
    for (key, row, status) in [
        (Key::PageUp, 1, "1/24 ↓14"),
        (Key::PageDown, 11, "11/24 ↑5 ↓9"),
        (Key::End, 24, "24/24 ↑14"),
        (Key::PageDown, 24, "24/24 ↑14"),
        (Key::Down, 1, "1/24 ↓14"),
        (Key::Up, 24, "24/24 ↑14"),
        (Key::PageUp, 14, "14/24 ↑8 ↓6"),
        (Key::Home, 1, "1/24 ↓14"),
    ] {
        list.handle_key(&key);
        let shown = screen(&list, 80);
        assert!(shown.contains(&format!("→ Row {row}\n")), "{shown}");
        assert!(
            shown.contains(&format!("{status} · Home/End · PgUp/PgDn")),
            "{shown}"
        );
    }
}

#[test]
fn submenu_pages_and_previews_use_the_filtered_values() {
    let mut choice = item("color", &[]);
    choice.values = (1..=24).map(|n| format!("quiet {n}")).collect();
    choice.values.push("loud".into());
    choice.current = "loud".into();
    let mut list = SettingsList::new(vec![choice]);
    list.handle_key(&Key::Enter);
    assert!(screen(&list, 24).contains("→ loud ✓"));
    list.handle_key(&Key::Char('q'));
    list.handle_key(&Key::PageDown);
    assert!(screen(&list, 24).contains("11/24 ↑5 ↓9 · PgUp/PgDn"));
    assert_eq!(
        list.highlighted(),
        Some(("color".into(), "quiet 11".into()))
    );
    list.handle_key(&Key::Char('z'));
    list.handle_key(&Key::End);
    assert_eq!(list.highlighted(), None);
    assert!(screen(&list, 24).contains("No match"));
    list.handle_key(&Key::Backspace);
    list.handle_key(&Key::End);
    assert_eq!(
        list.handle_key(&Key::Enter),
        ListOutput::Change("color".into(), "quiet 24".into())
    );
}

#[test]
fn separator_labels_search_and_save_raw_values() {
    let mut choice = item("separator", &["preset", "", " ", "  ", " · ", " | "]);
    for (raw, label) in [
        ("", "none"),
        (" ", "1 space"),
        ("  ", "2 spaces"),
        (" · ", "dot"),
        (" | ", "pipe"),
    ] {
        choice.current = raw.into();
        let mut list = SettingsList::new(vec![choice.clone()]);
        assert!(screen(&list, 24).contains(label));
        list.handle_key(&Key::Enter);
        list.handle_key(&Key::Text(label.into()));
        assert!(screen(&list, 24).contains(&format!("→ {label}")));
        assert_eq!(
            list.handle_key(&Key::Enter),
            ListOutput::Change("separator".into(), raw.into())
        );
    }
}

#[test]
fn narrow_rows_keep_current_values_marks_and_key_hints() {
    let mut choice = item("長い設定のラベル", &["contextRemaining"]);
    choice.current = "contextRemaining".into();
    let mut list = SettingsList::new(vec![choice]);
    let shown = screen(&list, 24);
    assert!(shown.contains("→ 長い… contextRemaining"), "{shown}");
    assert!(shown.ends_with("↑↓ · Enter · Esc close"));
    list.handle_key(&Key::Enter);
    assert!(screen(&list, 16).contains("… ✓"));
    assert!(screen(&list, 24).ends_with("Type · Enter · Esc back"));
    for width in 0..=40 {
        screen(&list, width);
    }
}

#[test]
fn palette_and_color_choices_show_swatches_without_changing_values() {
    for (id, value, swatch) in [
        ("theme", "ocean", "■■■■■"),
        ("foreground", "#56b6c2", "■■"),
        ("background", "accent", "■■"),
    ] {
        let mut list = SettingsList::new(vec![item(id, &[value])]);
        list.handle_key(&Key::Enter);
        assert!(screen(&list, 24).contains(swatch));
        assert_eq!(
            list.handle_key(&Key::Enter),
            ListOutput::Change(id.into(), value.into())
        );
    }
}

#[test]
fn submenu_filters_and_picks() {
    let mut list = SettingsList::new(vec![item("a", &["one", "two", "three"]), item("go", &[])]);
    assert_eq!(list.handle_key(&Key::Enter), ListOutput::None);
    assert_eq!(list.handle_key(&Key::Text("th".into())), ListOutput::None);
    assert!(list.render(40).iter().any(|line| line.contains("three")));
    assert_eq!(
        list.handle_key(&Key::Enter),
        ListOutput::Change("a".into(), "three".into())
    );
    assert_eq!(list.handle_key(&Key::Down), ListOutput::None);
    assert_eq!(
        list.handle_key(&Key::Enter),
        ListOutput::Change("go".into(), "yes".into())
    );
    assert_eq!(list.handle_key(&Key::Escape), ListOutput::Cancel);
    list.replace(vec![item("x", &[])], "missing");
    assert_eq!(
        list.handle_key(&Key::Enter),
        ListOutput::Change("x".into(), "yes".into())
    );
}
