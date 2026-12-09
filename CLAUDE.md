# Working on Aether DV

## The user manual

`app/ui/manual.md` is the user manual. It ships with the app (the **Manual** section, or F1) and is the operator's reference.

- Every change to what an operator sees or does updates the manual in the same pull request: a new or renamed button, field, view, setting, status word, default value, limit, or behaviour.
- Name on-screen words in bold, exactly as the app shows them. `app/tools/check_manual.py` fails CI when a bold word no longer appears in the UI files, when a section in the app's section list has no `##` section in the manual, or when the manual's version line does not match the app version.
- On a version bump, set the line `This manual describes Aether DV X.Y.Z.` after reviewing the manual for that release (see `docs/releasing.md`).
- Use only the Markdown the in-app viewer renders: `#` to `###` headings, paragraphs, `-` and `1.` lists (one level of nesting), pipe tables, fenced code, inline code, bold, and links. No HTML or images.

## Features page

`docs/features.md` compares Aether DV with D-RATS. Update it when a feature is added, tested at a new level, or planned, and keep the README's "Why try it" list consistent with it.
