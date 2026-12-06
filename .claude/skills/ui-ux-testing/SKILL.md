---
name: ui-ux-testing
description: Tests desktop and web UI/UX quality including headless rendering, state transitions, responsiveness, shortcuts, and visual verification.
allowed-tools: read_file, write_file, edit_file, run_command, browser_navigate, browser_inspect, capture_screen
pinned: false
strict: false
---

# UI & UX Testing Workflow

Verify both programmatic UI correctness and real visual/interaction ergonomics:

1. **Automated Headless UI Tests**
   - For native `egui` apps: write headless `egui::Context::run` tests covering **every tab, sidebar, modal, and inspector view** at both minimum window size (`1024×680`) and desktop size (`1440×900`).
   - Exercise all key UI states: empty/welcome state, active loading/streaming state, error banner state, pending approval state, and populated lists.
   - Verify rendered shapes are non-empty and zero panics occur during layout or interaction.

2. **Web UI & Visual Inspection**
   - For web/localhost interfaces, use `browser_navigate` (with `visual: true`) and `browser_inspect` (`links`, `text`, `network`) across Desktop (`1440×900`) and Mobile (`390×844`) viewports.
   - For live desktop windows, use `capture_screen` when visual verification is needed.

3. **UX Ergonomics Checklist**
   - Controls have clear labels, hover tooltips, and disabled states while operations are in flight.
   - Primary actions have keyboard shortcuts (`Cmd+Enter`, `Enter`, `Up/Down` history) and non-blocking feedback (spinners, progress badges, status HUD).
   - Errors are actionable and visible without hunting through terminal logs.
