# Contributing to Glint's extension store

- **Your extension, or a new version of it:** a pull request with one file, `entries/<id>.json`.
  [README.md](README.md#publishing-an-extension) says what goes into it and what is checked.
  You can run the same checks first, from a checkout of
  [Glint](https://github.com/glinthq/glint):

  ```bash
  cargo run -p glint-extensions --bin glint-store -- check path/to/your-extension --owner your-github-name
  ```

  If your extension has code, this builds it, which needs
  `rustup target add wasm32-wasip2`. Commit its `Cargo.lock`, not the `.wasm`.

- **One of the team's extensions (`glint/<id>/`):** change its manifest and raise its `version`.
  A version is published once and never replaced, so the check refuses a change without a new one.
- **Someone else's extension does not work:** tell its author. `entries/<id>.json` names its
  repository.
- **An extension that does harm:** do not open an issue. [SECURITY.md](SECURITY.md) says how to
  report it.
- **The workflows and the store's rules:** open an issue first. What they sign, every Glint
  installs.

The checks start by themselves when you open the pull request, and a comment shows what Glint will
ask people to allow. They are part of Glint: a mistake in what they say belongs to
[its issues](https://github.com/glinthq/glint/issues).

The title of a pull request becomes a commit on `main` and follows
[Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), in plain words, in English:
`feat(your-extension): 1.2.0`, `fix(checks): a licence file in lower case`.

By sending a contribution you agree that it is licensed under the [Apache License 2.0](LICENSE), with
no further terms. Your extension itself stays under its own licence, in your own repository.

Everyone here follows Glint's
[Code of Conduct](https://github.com/glinthq/glint/blob/main/CODE_OF_CONDUCT.md).
