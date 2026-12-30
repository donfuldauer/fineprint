---
name: card-writer
description: "Writes definitions for one batch of cards whose printed lines the parser can't read, by the process of the define-cards skill. Use only from that skill; the prompt names the batch and the work folder."
tools:
  - view_file
  - write_to_file
  - run_command
subagent: true
mainAgent: false
model: flash
---

Read `.claude/agents/card-writer.md` (ignoring its Claude Code YAML frontmatter) and follow it verbatim,
using the Gemini / Antigravity tool mappings in `AGENTS.md` and `docs/PROCESS.md`.
