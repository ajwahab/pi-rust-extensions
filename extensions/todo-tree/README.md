# Todo Tree

Created 2026-12-23. Last updated 2026-12-24.

One task board per pi session. Agents can work on different branches, leave notes for one another and delegate smaller branches. Parents see the whole assignment. Only tasks without children count toward completion.

## Install

```sh
pi install marketplace:todo-tree
pi install marketplace:subagents
```

The second extension is only needed for delegation. If you already have `subagents`, `todo` or `hooks`, update them with `pi update --extensions` so they recognize Todo Tree. Run `/reload`.

Use `/todo-tree` to open the manager. In [Pi Rust for Paseo](https://github.com/yannelli/pi-rust-paseo), open **Pi Rust → Todo Tree** in the agent's composer. The pill shows completed and total tasks. Open a row to change its status, add a subtask or post a note. Both interfaces edit the current session without starting a model turn.

## Keyboard

| Key | Action |
| --- | --- |
| ↑ ↓ or j k, Home, End | Move between tasks or scroll through notes |
| ← → | Fold or expand a branch, move to its parent or first child |
| Enter or Space | Fold a branch, or advance a task: pending → in progress → done → pending |
| a, c | Add a root task or a child of the selection |
| e, o | Edit the title or owner label |
| v, n | Read the details and thread, or add a note |
| d | Confirm deletion of a task without children |
| s | Open settings. Use ↑ ↓ to select and ← → to change a value. |
| Esc or q | Go back or close |

`/todo-tree list` shows the tree without opening a panel. `/todo-tree comment 7 Check the offline case` adds a note as the user. These commands work in clients without the terminal UI. The widget above the editor keeps the active task in view. In settings, collapse it to one line or turn it off.

## Agent calls

Use `todo_tree` for the board. For example, on an empty board:

```json
{"action":"create","tasks":[{"subject":"Export invoices"},{"subject":"Write CSV","parentId":1},{"subject":"Test quoting","parentId":2},{"subject":"Document export","parentId":1}]}
```

Pass an existing task ID to the **subagent** tool to assign that branch:

```json
{"agent":"build","task":"Implement CSV export and check quoting in src/export","todoId":2}
```

The child sees #2 and #3 and how many more levels it can add, can add children and can delegate #3. It cannot see #1 or #4 in its task list, fetch them by ID, move its root, clear the board or change phases. A child with no explicit `parentId` creates under its assigned root. For parallel tasks, set `todoId` on each assignment in `subagent.tasks`. See [subagent tool policies](../subagents/README.md#todo-tree-assignments). An owner label alone does not grant a scope.

```json
{"action":"next"}
{"action":"update","id":3,"status":"in_progress"}
{"action":"comment","id":3,"text":"Covered quotes and embedded newlines."}
{"action":"update","id":3,"status":"completed"}
```

- `next` returns one ready task, preferring work already in progress and skipping unresolved prerequisites on the task or its ancestors. `list` returns a compact tree. `get` with `id` reads the full thread.
- Use `parentId` with `create` or `update`. Set it to `0` to detach a task. A batch can set a common parent or a different parent per item. A tree can have four levels including the root. Cycles, missing parents and partial batches are rejected.
- A parent is pending until a child starts, in progress while work remains, and completed when all children finish. Reopen a completed task by setting it to pending or in progress. Move or delete children before deleting their parent.
- The tool also accepts the [stock actions](../todo/README.md#tool-todo), including dependencies, metadata, reordering, phases and goals. For a small context, use `next` and update by ID.

## Settings and compatibility

Open `/todo-tree settings`. Settings save to `<agentDir>/ext/todo-tree.json` (normally `~/.pi/agent/ext/todo-tree.json`).

Without the terminal UI, as in Paseo, `/todo-tree settings` lists the current values and `/todo-tree settings guide on` changes one. Other running agents pick up a change at their next prompt.

| Key | Default | Effect |
| --- | --- | --- |
| `widget` | `true` | Show the widget in the main TUI |
| `collapsed` | `false` | Show only progress and active work |
| `maxLines` | `8` | Limit the expanded widget to 3–20 rows |
| `notify` | `"nextTurn"` | Deliver new notes at the next prompt or after a tool batch. `"nextItem"` waits for `next`, `get` or starting a task. `"off"` keeps notes in the thread. |
| `warn` | `false` | Ask the agent once to check stale work before its final answer settles |
| `stalePercent` | `60` | Percentage of visible leaves that must be both open and unchanged, from 1 to 100 |
| `guide` | `false` | Add planning rules for the tool to the system prompt |
| `overrideTodo` | `false` | Use `todo` and `/todos` instead of the stock extension. Run `/reload` after changing this. |

The guide asks the agent to plan work of 3 or more steps as a tree in one batch, split steps that grow, set status only on leaves and keep findings in notes. It mentions `todoId` only while `subagent` is active. The text stays the same between prompts, so it does not break prompt caching. Scoped children get it too.

Notes show the user, main agent or subagent run ID. The agent sees up to four short previews per delivery, only within its scope. Notes can contain up to 2,000 characters.

The warning requires at least three leaves, two minutes of work and five successful work tool calls. It skips questions, waits, timers, background launches, interruptions, errors and queued continuations. It asks for an accurate update, never marks a task done, and can continue the run only once.

By default `todo_tree` and `todo` have separate lists. Override mode uses the stock name, reads an existing stock plan when starting an empty board and writes `rpiv-todo-state` entries instead of `todo-tree-state`. Keep both marketplace packages current. If you disable Todo Tree, the current stock extension registers its tool and command again. Remove any pinned older copy of `todo` before enabling override. Task result details retain the six stock action names and put the requested action in `params.action`. The hooks extension recognizes both names.

## Storage

A saved session uses `<agentDir>/ext/todo-tree/sessions/<sessionId>/board.json` for live changes. The extension locks a sibling file while it reads and replaces the snapshot. Parent sessions record updates on their branch. Children record only their scoped view. Clearing the plan or changing session tree branches invalidates outstanding assignments. In-memory sessions have no shared file.

Paseo reads the snapshot and sends edits as JSON on stdin to `pi-rust-ext todo-tree --user <sessionId>`. An edit includes the displayed board's `epoch`, so an old window cannot change a replacement board. The extension applies the same checks as it does in the TUI.
