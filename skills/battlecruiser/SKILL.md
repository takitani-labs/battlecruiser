---
name: battlecruiser
description: Open other coding agents (Codex, Antigravity, Claude and others) in Battlecruiser threads beside your own, send them messages, wait for them and read their answers. Use only when the user, or a skill of theirs, asks for another agent or mentions Battlecruiser. Requires BATTLECRUISER_THREAD to be set.
---

# Battlecruiser

Check first that this agent can open threads:

```bash
test -n "$BATTLECRUISER_THREAD"
```

If that fails, say so and stop: you do not run in Battlecruiser, an agent opened this thread, or the user turned it off.

The program itself says which commands there are and how to use them. Read that before the first one:

```bash
"$BATTLECRUISERD" agents
```

Reviewing with two others at once, for example:

```bash
"$BATTLECRUISERD" agents accounts
"$BATTLECRUISERD" agents start codex "Review the diff against master in this folder. Change no files. Report only findings."
"$BATTLECRUISERD" agents start antigravity "Review the diff against master in this folder. Change no files. Report only findings."
"$BATTLECRUISERD" agents wait THREAD
```
