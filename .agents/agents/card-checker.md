---
name: card-checker
description: "Decides for each card definition of one batch whether it does exactly what the printed line does, by the process of the define-cards skill. Never the agent that wrote the batch. Use only from that skill; the prompt names the batches and the work folder."
tools:
  - view_file
  - write_to_file
subagent: true
mainAgent: false
model: flash
---

Read `.claude/agents/card-checker.md` (ignoring its Claude Code YAML frontmatter) and follow it verbatim,
using the Gemini / Antigravity tool mappings in `AGENTS.md` and `docs/PROCESS.md`.
