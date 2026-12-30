# Security

Please report it privately, not in an issue or a pull request:

- through GitHub: this repository's **Security** tab, **Report a vulnerability**; or
- by email to hello@tryglint.dev, with "security" in the subject.

We answer within a week.

## What to report here

- **An extension that does harm:** it steals, destroys or breaks something, or does what the
  sentences shown before its install do not say. Name the extension and its version, and say what it
  did. A malicious or dangerous version is withdrawn: every Glint removes it at its next check and
  says why ([README.md](README.md#withdrawing-a-version)).
- **A way past the store's checks:** an archive that was not built from the reviewed source, an
  index without the store key's signature that Glint accepts, a permission that a pull request can
  hide from the review, or a pull request that runs its own code in `check.yml`.

A vulnerability in Glint itself belongs to
[its own repository](https://github.com/glinthq/glint/security).
