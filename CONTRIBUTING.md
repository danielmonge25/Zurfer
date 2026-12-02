# Contributing to Zurfer

Thanks for helping. Zurfer does a few things extremely well and leaves
everything else out, so **the best contributions are often deletions**.

## Before you start

- Read the non-goals in the [README](README.md). Features on that list
  (bookmarks, sync, extensions, saved history, telemetry, ...) will not be
  accepted, however well made.
- For anything bigger than a small fix, open an issue first so we can agree
  on the approach.
- Security problems: see [SECURITY.md](SECURITY.md), never a public issue.

## Building

Windows 10/11 x64 with Rust stable (MSVC), the Visual Studio C++ build tools
and the Windows 11 SDK.

```sh
cargo build --release
cargo test --workspace
```

## Pull requests

- Branch from `main`; `main` must always build.
- Keep PRs small and focused, one change each.
- Commit messages follow [Conventional Commits](https://www.conventionalcommits.org):
  `feat:`, `fix:`, `perf:`, `docs:`, `chore:`, `ci:`, `test:`.
- Before pushing: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`.
- **New dependencies** need a reason in the PR: size, licence, and why we
  can't do without it. Prefer none. `cargo deny check` must pass.
- Every `unsafe` block needs a `// SAFETY:` comment explaining why it is sound.
- Public functions get rustdoc comments.
- Add a line to `CHANGELOG.md` under "Unreleased" for user-visible changes.

## Licence

By contributing you agree that your contribution is licensed under the
[MPL-2.0](LICENSE), like the rest of Zurfer.
