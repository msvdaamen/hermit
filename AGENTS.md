# Agent notes

What to know when working on or reviewing Hermit that the code doesn't say by itself.

## Commit and pull request titles

Pull requests are squashed into one commit titled as the pull request, and Hermit's changelog is
made from those titles, so title each with [Conventional Commits](https://www.conventionalcommits.org):
`<type>(<optional scope>): <description>`, lowercase, saying what changes for the user.

- `feat` for something users can do that they couldn't, `fix` for something that works now, `perf`
  for something faster. These are what users notice, and what the release notes list first.
- `refactor`, `docs`, `style`, `test`, `build`, `ci`, `chore` or `revert` for the rest, which the
  release notes list under "Other changes".
- `!` after the type (`feat!: …`) for a breaking change.

A `Changelog: …` line in the description explains more than the title can, for users. The PR
title workflow checks titles with `cargo run -q -p hermit-release -- check-title "<title>"`.

## Versions

The version comes from the release's git tag, not from `Cargo.toml`, whose version stays `0.0.0`.
The release workflow sets `HERMIT_VERSION` at build time, which `hermit_base::VERSION`
(`crates/base/src/lib.rs`) reads. Don't bump the version in the root `Cargo.toml`.

## Workspace

Hermit is a Cargo workspace: the app is `crates/hermit`, the crates it is built from sit beside it
in `crates/` (README.md lists them), and the release tool is `tools/release`.
Dependency versions are set once, in the root `Cargo.toml`'s `[workspace.dependencies]`; a crate
takes what it uses with `name.workspace = true`.

A feature crate, such as `crates/calculator`, owns its logic, its GPUI state and the rows or
controls that show it, and never depends on the app or on another feature. The app
(`crates/hermit`) starts it and decides where what it draws goes. When a feature needs something
from above it, the app hands it over: what the launcher lists is given to `search`, as a source of
each kind of item, and the saved shortcut to `hotkey`, which never reads the preferences. README.md
says which crates may use which.

The one feature another may depend on is `search`: a crate with items for the launcher builds
them from the types of `search` and offers them to the app, which registers them: a `Source`, as
`crates/apps` does, or a `Command` for the app to list among Hermit's own. `search` depends on no
such crate.

`crates/hermit/tests/layering.rs` checks which crates use which, and lists every crate in
`crates/` with its layer: add a new crate there. When it fails, move what the crate needs to
where the app can hand it over; do not add an exception.

What a feature needs of the launcher, it gets without the launcher naming it:

- An item's id is its own among the items of its kind, and a command's among all commands,
  whichever crate they come from. Of two with one id, only the first is listed.
- An item or command that cannot do its work returns an error worded for the user, which the
  launcher shows, staying open.
- An item or command may show a `Page` in the launcher. The page's view emits `PageEvent::Back`
  or `PageEvent::Close` to have the launcher return to the search or close; it never closes the
  window itself. The launcher hears the page only once it has it, so when there is no page to
  show, building it returns an error instead.
- A page shows its text, messages and status line with `ReadOnlyText`, `Message` and `StatusLine`
  of `hermit-ui`. One that acts on Enter leaves out a held one (`KeyDownEvent::is_held`): the Enter
  that ran the command may still repeat.
- To know something of the app the user was in, a feature offers a `fn(&mut App)`, which the app
  hands to `launcher::init` to call right before the launcher opens.
- To work with the text selected in that app, a feature depends on `hermit-selection`, a service,
  and calls `hermit_selection::read` from a `Page`, so the launcher keeps focus until the text is
  there. The app already notes which app to read from.
- To put text in place of what is selected there, the page calls `hermit_selection::replace` once
  the user confirms, then emits `PageEvent::Close`: the text is pasted only after the launcher
  has closed, and the clipboard then gets back what it held. When the text could not be replaced,
  the outcome says whether it is on the clipboard, so tell the user no more than that. A page
  that does this on Enter waits until the key is let go, as `crates/writing` does: held on, it
  would go on in the user's app, over the selected text.
- Text from the clipboard may be a password. Show it, and send it anywhere only once the user
  agrees.
- To have an AI work on a text, a feature depends on `hermit-ai`, a service, and calls
  `hermit_ai::ask` from a `Page`. Show its errors in the page, with their `detail`, which must not
  be logged. The system may prompt for the API key, which closes the launcher; the key is
  remembered, so the user can just run the command again.
- A feature whose items changed calls `hermit_search::rescan` with their kind, which does
  nothing when the app left its source out. A source listed
  with `Source::scanned` is also read each time the launcher opens; one too slow for that, or
  that always knows of its changes, is listed with `Source::scanned_on_request`.

What a crate offers other crates' tests (a fake backend, a temporary folder) sits behind its
`test-support` feature, as `#[cfg(any(test, feature = "test-support"))]`, and the crates that test
with it turn the feature on under `[dev-dependencies]`. A release build has none of it.

Name a new crate `hermit-<part>`: telemetry sends the spans and events of crates named `hermit…`,
and drops everyone else's.
