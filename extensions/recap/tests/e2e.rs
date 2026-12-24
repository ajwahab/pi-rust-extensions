//! The `recap` tool under the real pi binary in JSON mode.

use pi_ext_e2e::{Run, Turn, cargo_bin, json, pi_bin_or_skip};

#[test]
fn recap_tool_ends_the_run_without_another_model_request() {
    if pi_bin_or_skip().is_none() {
        return;
    }
    let args = json!({ "headline": "The fix is in.", "done": ["Fixed the parser"] });
    let output = Run::new(cargo_bin("pi-rust-ext", "pi-rust-ext-extra"))
        .args(["recap"])
        .turns([Turn::tool_call("recap", args), Turn::text("not requested")])
        .prompt("Recap the parser fix")
        .run()
        .unwrap();
    assert!(output.status.success(), "{}", output.stderr);
    assert!(output.tool_names(0).contains(&"recap".to_string()));
    assert!(
        output
            .system_prompt(0)
            .contains("Call `recap` only when the user explicitly asks for a recap")
    );
    assert_eq!(
        output.tool_result_text("recap").as_deref(),
        Some("The user sees the recap. End your turn without repeating it.")
    );
    assert_eq!(
        output.requests.len(),
        1,
        "terminate ends the run after the tool"
    );
}
