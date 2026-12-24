mod support;

use support::*;

fn active() -> StatusSnapshot {
    StatusSnapshot {
        fast_mode: Some(FastMode {
            available: true,
            active: true,
        }),
        ..snapshot()
    }
}

#[test]
fn every_preset_preserves_fast_mode_on_crowded_lines() {
    let mut state = active();
    state.model.as_mut().unwrap().id = "gpt-6.3-astra".into();
    state.thinking = "persistent".into();
    for preset in preset_names() {
        let layout = builtin(json!({"preset": preset}));
        for width in [1, 2, 4, 7, 18, 32, 40, 80, 120, 240] {
            let lines = layout.render(&state, width);
            assert!(
                lines.iter().all(|line| visible_width(line) <= width),
                "{preset}: {width} {lines:?}"
            );
            let text = plain(&lines).join("\n");
            if width >= 4 {
                assert_eq!(text.matches("FAST").count(), 1, "{preset}: {width} {text}");
            }
            if width >= 18 && preset != "cursor" {
                assert!(text.contains("persistent"), "{preset}: {width} {text}");
            }
        }
    }
}

#[test]
fn custom_layout_shows_speed_once_and_honors_its_position_and_color() {
    let layout = builtin(
        json!({"segments":[["provider","modelWithReasoning","fill","contextBar"],["fastMode","dir"]],
        "colors":{"fastMode":"#abcdef"}}),
    );
    let lines = layout.render(&active(), 100);
    assert_eq!(plain(&lines)[1], "⚡ FAST • node-cli");
    assert!(!lines[0].contains("FAST"));
    assert!(lines[1].contains("\x1b[1m") && lines[1].contains("171;205;239"));
    let mut state = active();
    state.fast_mode = None;
    assert_eq!(plain(&layout.render(&state, 100))[1], "node-cli");
}

#[test]
fn display_policy_never_enables_an_unsupported_model() {
    let mut state = active();
    let show = |mode: &str, state: &StatusSnapshot| {
        let layout = builtin(json!({"fastModeDisplay":mode,"segments":["modelWithReasoning"]}));
        plain(&layout.render(state, 80)).join("")
    };
    assert_eq!(show("active", &state), "gpt-6.1-sol high • ⚡ FAST");
    assert_eq!(show("hidden", &state), "gpt-6.1-sol high");
    state.fast_mode.as_mut().unwrap().active = false;
    assert_eq!(show("active", &state), "gpt-6.1-sol high");
    assert_eq!(show("available", &state), "gpt-6.1-sol high • Fast off");
    state.fast_mode.as_mut().unwrap().available = false;
    assert_eq!(show("available", &state), "gpt-6.1-sol high");
}

#[test]
fn split_controls_stay_visible_when_the_path_and_model_do_not_fit() {
    let mut state = active();
    state.thinking = "persistent".into();
    for segments in [
        json!(["cwd", "model", "fill", "thinking"]),
        json!(["modelWithReasoning", "fill", "fastMode", "branch"]),
        json!(["fastMode", "fill", "modelWithReasoning"]),
    ] {
        let layout = builtin(json!({"segments": segments}));
        for width in [18, 24, 32] {
            let lines = layout.render(&state, width);
            let text = plain(&lines).join("");
            assert!(visible_width(&text) <= width, "{text}");
            assert!(
                text.contains("persistent") && text.contains("FAST"),
                "{width}: {text}"
            );
        }
    }
}

#[test]
fn codex_layout_honors_a_hidden_indicator() {
    let layout = builtin(json!({"type": "codex", "fastModeDisplay": "hidden"}));
    assert!(
        !plain(&layout.render(&active(), 120))
            .join("")
            .contains("FAST")
    );
}

#[test]
fn routed_thinking_stays_with_the_right_model() {
    let mut state = active();
    state.routed = Some(("physical".into(), Some("low".into())));
    let layout = builtin(json!({"segments":["modelWithReasoning"]}));
    assert_eq!(
        plain(&layout.render(&state, 80)),
        ["gpt-6.1-sol high → physical low • ⚡ FAST"]
    );
}
