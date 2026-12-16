# Agent Mode

The **Agent | Editor** switch at the top left changes the whole window between the code editor and a full-window **Fahh Local** chat.

---

## Agent mode

- Your chat sessions are listed on the left. Click one to resume it, or start a new one.
- `Ctrl+Shift+A` searches sessions by title.
- The open folder stays the agent's workspace: edits it makes show up when you switch back to Editor.
- `Ctrl+Shift+P` (command palette) works in both modes.

## Fahh Local features

- **Modes:** Ask (normal), Auto-edit (accept edits), Smart (a judge model screens commands), Plan (read-only, writes a plan), Bypass (asks for nothing; deny rules still apply).
- **Slash commands:** type `/` in the input for the list, including `/loop` (repeat a prompt) and subagents for parallel work.
- **Approvals:** file edits and commands ask first in Ask mode; Auto-edit applies edits; fetching a web page asks first in every mode but Bypass.
- **`@` mentions** insert a reference into the prompt as text (the agent reads the file itself); `@file` lists every workspace file matching what you type.

See [Fahh Local Agent](Fahh-Local-Agent) for providers and models.
