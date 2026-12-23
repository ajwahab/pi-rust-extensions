# recap

Created 2026-12-23. Last updated 2026-12-23.

Recaps that keep the latest state of the work in view. Two cases make a thread hard to read when you come back to it:

- The agent writes its summary, then a background task, timer, or subagent finishes and wakes it. The agent does a few more steps and writes a short reply, and the summary is now far up in the chat.
- The agent works for a long time, and the last message alone does not tell you where things stand.

A recap covers the work since your last message. The preview shows the outcome and up to three items. Actions come first, then running jobs, then results. For example:

```text
Background sync passed all checks.

- Needs you: Test uploads on your phone
- Running: Code review
```

Use `/recap full` to read the saved details without another model call.

## Writers

| Writer | How | Cost |
| --- | --- | --- |
| The agent | The agent calls the `recap` tool as its last action. The call ends the run, so the agent writes no extra reply. | None |
| A model | One `llm.complete` call over the recent session, with the model you pick or the session model. | One model call |
| Digest | Built from the session: the agent's last full report (its latest message of 400 characters or more), then one line for each message and notice that came after it. | None |

The agent writes its own recap when the tool is on and the model follows the tool guidelines. The extension writes one when a trigger matches and the newest recap is older than the agent's last step. `writer` picks the model or the digest. A failed model call falls back to the digest.

## Triggers

When a run ends (`agent_settled`, not aborted), the extension writes a recap when one of these is true and no current recap exists:

| Trigger | Config | Default |
| --- | --- | --- |
| The agent ran again after it had answered, for example for a background result | `afterFollowUps` | on |
| The work since your last message took at least this many minutes | `afterMinutes` | 10 |

`/recap` writes one at any time. A new run or a new message from you cancels a recap that is still being written, and the next run end writes a new one.

## Where it shows

| Mode | Recap |
| --- | --- |
| TUI | A card with up to two lines per headline or item. The expand key (`ctrl+o`) shows the full text, timing and writer. |
| TUI with `widget` on | The card, and the newest recap above the editor: the headline, then the items that need you, still run, or are done, in at most `widgetLines` lines. It stays while more runs follow and goes away when you send a message. |
| `rpc` and ACP | One message (`ui.notify`) with a headline and a short list. When the preview omits details, it points to `/recap full`. At a run end, pi waits for the recap (up to 90 seconds), so the message comes before the turn ends. |

Digest previews show the latest update and a line from the last report. The full digest includes earlier updates.

Recaps are `custom` session entries, so they stay in the session and are not sent to the model. A resumed session shows the cards again, and the widget shows the newest recap since your last message.

## Paseo

Paseo runs pi-rust in one of two ways, and the recap works in both:

| Paseo provider | How pi runs | Recap |
| --- | --- | --- |
| Pi (`extends: "pi"`) | `pi --mode rpc` | An info box at the end of the turn. A recap after a background result ends the turn that the result started. |
| ACP (`extends: "acp"`, `pi --mode acp`) | ACP agent | An agent message rendered as Markdown. Paseo folds the earlier messages of a turn, so the recap is the message the turn shows. |

Paseo keeps the recap in its own timeline, so it stays after a daemon restart. `/recap` and its arguments work from the Paseo composer, which lists `/recap` for the Pi provider. `/recap settings` shows each menu as a Paseo question card. Paseo has no widget above the editor. With the ACP provider in Auto mode, Paseo asks before each `recap` tool call, because pi-rust does not pass tool annotations from native extensions.

## Tool

| Tool | Parameters | Result |
| --- | --- | --- |
| `recap` | `headline` (one sentence), `done?`, `needs_you?`, `running?` (lists of short items) | Shows the recap and ends the run (`terminate`). |

The tool guidelines ask the agent to call `recap` last after work of several steps and after it handles a background result, timer, or subagent message, and to put its summary there instead of repeating it as text. Set `tool` to `false` to remove the tool.

## Command

| Command | Action |
| --- | --- |
| `/recap` | Writes a recap now with the configured writer. |
| `/recap full` | Shows the latest saved recap since your last message. |
| `/recap digest` | Writes a digest now, without a model call. |
| `/recap clear` | Removes the recap above the editor. |
| `/recap settings` | Opens a menu for the settings below and writes the global file. It uses only select dialogs, so it works in the TUI, Paseo, and ACP clients. Outside the TUI, the model list holds the configured model and the `--models` scope, and the widget setting is left out. |

ACP clients do not list extension commands, but `/recap` works when you type it.

## Config

`<agentDir>/ext/recap.json`, then `<cwd>/.pi/ext/recap.json` (project keys win). `model`, `thinking`, and `instructions` apply from the project file only in a trusted project. In a git worktree without the project file, the main checkout's copy applies.

| Key | Default | Use |
| --- | --- | --- |
| `auto` | `true` | Write recaps when a trigger matches |
| `writer` | `"model"` | `"model"` or `"digest"` |
| `afterFollowUps` | `true` | Trigger after the agent ran again following its answer |
| `afterMinutes` | `10` | Trigger after work of at least this many minutes; `0` turns it off |
| `model` | session model | Model of model recaps as `provider/id` |
| `thinking` | unset | Reasoning level of the model call, such as `low` |
| `instructions` | unset | Text added to the model prompt, for example the language of the recap |
| `tool` | `true` | The `recap` tool for the agent |
| `widget` | `false` | The newest recap above the editor in the TUI |
| `widgetLines` | `3` | Lines of the widget, from 1 to 10 |

```json
{
  "model": "anthropic/claude-haiku-4-5",
  "widget": true,
  "afterMinutes": 5
}
```

## Files

Each recap is a `custom` entry with `customType` `recap` and data `{ source, headline, sections: [{ title, items, plain? }], createdAt, runs, minutes, model? }`. `source` is `agent`, `model`, or `digest`.

## Tests

`cargo test -p pi-ext-recap` runs unit tests (episode boundaries, triggers, the transcript, reply parsing, the digest, card and widget lines, the message for RPC and ACP clients, config layering), protocol tests against an in-memory host (the trigger in TUI and `rpc` mode, the tool, the digest fallback, cancellation, the widget, settings through select dialogs in `rpc` mode), and one test under the real pi binary that checks the tool ends the run.
