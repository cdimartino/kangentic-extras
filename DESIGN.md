# Design notes

The starting point is a repeatable change that can be reviewed before it touches a project. The best place for long-term support is inside [Kangentic](https://github.com/Kangentic/kangentic), where the app can validate and apply changes using its own configuration model.

## What belongs in a template?

A template transfers a small selection of behavior between existing columns. Each destination retains its own identity and history. Exact names are a useful default, but two columns named Review can serve different purposes. Confirm the preview. Explicit groups cover shared intent when names differ.

The current tool copies effective values from the last database snapshot. It writes only differences. Future updates to the source do not automatically change the destination. A full clone of a project folder would risk copying secrets, machine paths, hooks, and other project-specific state.

## Ideas to explore upstream

| User need | Candidate design | Question to resolve |
| --- | --- | --- |
| A prompt available everywhere | Personal prompt library with stable IDs, board exceptions, and a visible source label | When a board overrides a prompt, how should users compare revisions? |
| A familiar setup for a new project | Choose a template at creation and preview mapped columns, including missing ones | Which columns should be optional? |
| Change a stage across many boards | Assign a reusable stage tag independent of the display name and local column ID | Can one stage map to several columns on a board? |
| Reconcile drift | Compare inherited defaults, team settings, and personal overrides side by side | Should a setting be pinned or follow its template? |
| Safe bulk editing | A supported API for versioned previews, validation, per-board results, and undo | What should happen if a board changes after preview? |

A useful first experiment would be a native read-only comparison of two boards. It could highlight differences and ambiguous matches before exposing any write controls. Keep script execution, permission changes, and external actions outside ordinary template import.
