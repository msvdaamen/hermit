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
The release workflow sets `HERMIT_VERSION` at build time, which the app's `VERSION`
(`crates/hermit/src/main.rs`) reads. Don't bump `Cargo.toml`'s version.

## Crates

Hermit is a workspace of a few crates in `crates/`: the app, `crates/hermit`, and one crate per
group of parts that change together (README.md lists them, and which may use which). Keep it that
way when adding code:

- New code goes in a module of the crate it belongs with. It gets a crate of its own only when
  something else must be kept from reaching into it, as the launcher is kept from the features it
  lists.
- A result provider (`search`, `calculator`) never depends on another, and the launcher and
  `settings` depend on none. When two must meet, the app (`crates/hermit/src/main.rs`) passes one
  to the other: commands are given to `search`, result providers to the launcher.
- Something new in the launcher's list is a `hermit_launcher::results::ResultProvider`, not a
  change to the launcher.
- What a crate offers other crates' tests (a fake backend, a placeholder value) sits behind its
  `test-support` feature, as `#[cfg(any(test, feature = "test-support"))]`, and the crates that
  test with it turn the feature on under `[dev-dependencies]`. A release build has none of it.
- Dependency versions are set once, in the root `Cargo.toml`'s `[workspace.dependencies]`.
