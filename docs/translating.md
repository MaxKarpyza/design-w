# Translating the interface

The UI ships in English and Russian only (spec R23). `crates/ui-egui/locales/` holds two catalogs:
`en.toml` and `ru.toml`. The build (`crates/ui-egui/build.rs`) bakes both in; the language picker
lists only what is there.

English is the key and the fallback: an English UI string is its own key, so a missing Russian row
shows English instead of failing. Command ids never translate. Russian may translate a command's
label and a menu wording by id under `[commands]` and `[menu]`; English does not need those tables,
because the engine's English label is the fallback.

## What is checked

- `english_and_russian_share_every_key` fails when `[ui]` differs between the catalogs, so a string
  added to English must get a Russian row.
- `catalogs_have_known_keys_and_matching_placeholders` fails on a key the code never looks up and on
  a `{name}` mismatch between the catalogs.
- `cargo xtask i18n-report` prints, per language, the UI strings, command labels and menu wordings
  that have no row yet.

## Adding a string

1. Add the English row to `en.toml` (or use the English text as the key directly in the code).
2. Add the Russian row to `ru.toml` with the same `{placeholders}`. For counts, use the inline
   plural table (`one`, `few`, `many`, `other`) as the existing rows do.
3. Run `cargo test -p design-w-ui-egui --lib i18n`.

Do not add a third catalog: the product scope is two languages (R23).
