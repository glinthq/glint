# Security

## Reporting a vulnerability

Please report it privately, not in an issue or a pull request:

- through GitHub: the repository's **Security** tab, **Report a vulnerability**; or
- by email to hello@tryglint.dev, with "security" in the subject.

Say what is affected, how to reproduce it, and what an attacker gains. We answer within a
week, agree on a fix and a date with you, and credit you in the release notes unless you would
rather not be named.

## What is supported

Only the newest release gets fixes. Glint updates itself, and a fix ships as a new release.

## What matters most

- **Updates.** Glint installs a new version only with a valid signature of the release key,
  whose public half is compiled in (docs/RELEASING.md). A way to make Glint accept an archive
  or feed without that signature, or to roll it back to an older version, is a vulnerability.
- **Untrusted folders.** Opening a folder you have not trusted must not run its code: git
  hooks and filters, language servers, linters, formatters, tasks, an agent's hooks or MCP
  servers. A way around that is a vulnerability.
- **Extensions.** The store's index is signed and every archive's SHA-256 is checked
  (docs/EXTENSIONS.md). A way to install an archive the index does not vouch for is a
  vulnerability.
