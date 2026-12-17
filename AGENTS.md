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
them from the types of `search` and offers them to the app, which registers them. `crates/apps`
offers a `Source`, and `crates/selection` a `Command` for the app to list among Hermit's own.
`search` depends on no such crate.

What a crate offers other crates' tests (a fake backend, a temporary folder) sits behind its
`test-support` feature, as `#[cfg(any(test, feature = "test-support"))]`, and the crates that test
with it turn the feature on under `[dev-dependencies]`. A release build has none of it.

Name a new crate `hermit-<part>`: telemetry sends the spans and events of crates named `hermit…`,
and drops everyone else's.
