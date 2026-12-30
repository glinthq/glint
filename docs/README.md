# Glint's docs

Where to start, depending on what you came for.

## Using Glint

- [README](../README.md): what Glint is, how to install it, its keys and configuration.
- [EXTENSIONS.md](EXTENSIONS.md): writing an extension and publishing it to the store.
- [CHANGELOG](../CHANGELOG.md): what changed in each release.

## Changing Glint

Read these before your first pull request, in this order:

1. [CONTRIBUTING](../CONTRIBUTING.md): building, checking a change, commits.
2. [ARCHITECTURE.md](ARCHITECTURE.md): the crates, what each may depend on, and the GPUI
   facts that save hours.
3. [DESIGN.md](DESIGN.md): how Glint looks and behaves. The mockups it refers to are in
   [design/mockups/](design/mockups/), as HTML you open in a browser.
4. [ROADMAP](../ROADMAP.md): what is planned next.

## How the work is recorded

- [harness/](harness/): how coding agents work in this repository. With
  [AGENTS.md](../AGENTS.md) and [CLAUDE.md](../CLAUDE.md), it is the working agreement for
  anyone who changes Glint with an agent: [LESSONS.md](harness/LESSONS.md) collects
  mistakes turned into checks, and [OWNER-PRINCIPLES.md](harness/OWNER-PRINCIPLES.md) the
  product decisions that reviews check against.

## Running the project

- [RELEASING.md](RELEASING.md): how a release is built, signed and published, and where
  updates are served from.
- [OPEN-SOURCE.md](OPEN-SOURCE.md): who may merge and release, what a stranger's pull request runs,
  and what is kept elsewhere.
- [../infra/](../infra/): the servers and the CI: the site, the update feed, the
  extension store, the checks of the workflows.
