# How the public repository is run

Who may change `glinthq/glint` and `glinthq/extensions`, what a stranger's pull request runs, and
what is kept elsewhere.

## Where it starts

The first commit is Glint as it was on the day it opened. The history before that day, the feature
specs and the research notes are in the maintainers' private archive, together with what sets up
their own servers. Where a decision matters to a reader of the code, a comment or a document here
says it in full, and nothing points there.

The older releases stay there too. Glint updates to the newest one, whichever version it was.

## Who may release and merge

Only the owner (`wasborntowin`) may change `main` and publish a release. Everyone else sends a pull
request, and only the owner merges it.

- **`main`** (`.github/rulesets/main.json`): only the owner may update it, which covers a push
  and the merge button alike. No one may force-push or delete it (`main-history.json`), the owner
  included, so a checkout from before the opening day cannot put its history in the place of this
  one. `glinthq/extensions` has this second rule alone: its `publish.yml` writes `index-state.json`
  to `main`, and a ruleset cannot except a workflow. There the owner is the only one who may write
  at all.
- **A pull request lands as one commit** under its title, with a message of the owner's own. GitHub's
  lists everyone who committed as a co-author, and `.github/workflows/commits.yml` refuses that, as it does
  a title of another form ([CONTRIBUTING.md](../CONTRIBUTING.md), "Commits and pull requests").
- **Release tags** (`.github/rulesets/release-tags.json`): only the owner may create, move or
  delete a tag `v*`. A tag push is what starts `release.yml`, so this is the lock on releases.
  Moving an unpublished tag ([RELEASING.md](RELEASING.md)) still works for the owner.
- **Every other branch** (`.github/rulesets/signed-branches.json`) takes signed commits alone, the
  owner's included. Most commits from before the opening day have no signature, so a checkout that
  still holds them cannot publish that history here by pushing a branch. A tag it could: the owner may
  push `v*`, and no rule covers other tags. Such a checkout keeps the archive as its `origin`. A fork
  needs none of this: its commits land as one, which GitHub signs. For that no rule may ask for
  signatures on `main`, or GitHub would look at the fork's own commits and refuse the merge. What the
  owner pushes to `main` is signed all the same: a branch that takes `main` in is checked for those
  commits as well. To sign with the SSH key you push with:

  ```bash
  git config --global gpg.format ssh
  git config --global user.signingkey ~/.ssh/id_ed25519.pub
  git config --global commit.gpgsign true
  gh ssh-key add ~/.ssh/id_ed25519.pub --type signing
  ```

- **The Release workflow** refuses in its first step a run that anyone but the owner started,
  "Run workflow" and re-runs included.
- **Secrets** are kept in environments, and an environment admits only the refs named in its
  settings. `release` holds the release key and admits the tags `v*`; `site` holds what deploys
  tryglint.dev and admits `main`; `store`, in `glinthq/extensions`, holds the key that signs the
  store's index and admits `main`. A workflow on any other branch gets none of them.
- **Publishing the draft release** needs write access to the repository; there is no
  narrower right for it. So everyone else stays at Triage or below.
- **Roles.** Rulesets name the owner by account id (348170372), so a renamed account keeps its
  rights. An administrator of the repository or the organization can change rulesets, so the owner
  stays the only one.

Before anyone else gets write access to `glinthq/extensions`, close its `main` as this one is closed,
since what is on it gets the store key. The rule then names the owner and a GitHub App of the project's
own. The App's key goes into the `store` environment, and `publish.yml` commits with the App's token.

## What a pull request runs

- **On GitHub's runners alone.** No machine of ours runs anyone's pull request. Checking one out runs
  nothing either. Building it, a commit on it and its scripts do, so read it first.
- **After a maintainer says so.** The first run of a pull request from outside waits for approval
  (Settings → Actions → General, "Require approval for all external contributors"). Before you
  approve one, read what the pull request changes under `.github/`, in `scripts/` and in any
  `build.rs`: the run executes its files, not those of `main`.
- **With nothing to take.** A fork's run gets a token that can only read, and no secret.

`glinthq/extensions` checks a pull request without waiting for anyone. `check.yml` runs as it is on
`main` and has no secret. An extension's code is built in a job of its own, whose token can only read, and
the job that may comment on the pull request takes everything as data.

## What does not depend on it

- **Updates.** `dl.tryglint.dev` serves the newest release of this repository (RELEASING.md, "Where
  releases live"), and Glint installs it only with the release key's signature.
- **The extension store.** `infra/extensions-worker` reads the public releases of
  `glinthq/extensions`.
