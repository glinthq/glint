# The server's side of tryglint.dev's deploy

A push to main that changes the site runs `.github/workflows/site.yml` on GitHub's runner. That
workflow runs `site/scripts/deploy.sh`, and every call `deploy.sh` makes on the server goes through the
wrapper in this folder.

| File | Installed as | What |
|---|---|---|
| `glint-site-deploy` | `/usr/local/bin/glint-site-deploy`, root's, 0755 | the forced command of the CI key, and the one way `deploy.sh` changes the server |
| `glint-site-start` | `/usr/local/sbin/glint-site-start`, root's, 0755 | creates the `glint-site` container anew on a Node version; the only command the sudoers rule of `glint-deploy` allows |
| `compose.yml` | `/etc/glint-site/compose.yml`, root's, 0644 | the container: Node from the release, the release mounted read-only, the network `tryglint` alone, no port; the address of our Umami and, when there is one, the key file `/etc/glint-site/stats.env` |
| `test_server.py` | — | `python3 infra/site-server/test_server.py`: the wrapper, `glint-site-start` and `compose.yml`, against a temporary root |

Nothing here is installed by a deploy. A maintainer installs these files as root, with a script that
also makes the user `glint-deploy` and the front door's block for `tryglint.dev`. That script knows
the rest of the server too, so it is kept outside this repository.

## Who may do what

- **The CI key**, the secret `GLINT_SITE_SSH_KEY` of the environment `site`, logs in as
  `glint-deploy`, restricted: `restrict,command="/usr/local/bin/glint-site-deploy"`. It can make the
  requests below and nothing else: no shell, and no port forwarding. Through `rrsync -wo`, rsync
  writes only under `/opt/glint-site-app/releases/`.
- **`glint-deploy`** may run one command as root: `glint-site-start <version>`. That script takes a
  Node version and nothing else. The container's mounts, network and privileges are in the
  root-owned `/etc/glint-site/compose.yml`.

So a commit on main, or the CI key, can change what tryglint.dev serves, and nothing else on the
server.

## The wrapper's requests

| Request | Does |
|---|---|
| `glint-site-deploy status` | the root, the live release and its commit, the releases newest first (with commit and Node), the release whose start last succeeded, the lock |
| `glint-site-deploy begin <holder>` | takes the lock (`/opt/glint-site-app/.lock`). Refused (exit 4) while another holder has had it for under 30 minutes |
| `glint-site-deploy rsync <holder> --server … <id>.part/` | rsync's server side, handed to `rrsync -wo /opt/glint-site-app/releases`. The upload goes to `<id>.part/` |
| `glint-site-deploy seal <holder> <id>` | the finished upload becomes `releases/<id>`. An upload cut off part-way stays `.part`: never listed, never switched to, removed by the next `prune` |
| `glint-site-deploy switch <holder> <id> <commit\|->` | points `current` at `releases/<id>` and records the commit in `commits/<id>` (`-` keeps the recorded one) |
| `glint-site-deploy start <holder>` | `sudo -n glint-site-start <the live release's .node-version>`; on success, records the release in `started` |
| `glint-site-deploy prune <holder>` | keeps the three newest releases and the live one |
| `glint-site-deploy end <holder>` | gives the lock back |

Anything else exits 2 and changes nothing. Every request and its exit code go to
`/var/log/glint-site-deploy.log`.

## The first switch

`glint-site-start` makes the container `glint-site` with Docker Compose, and Compose refuses while
another container has that name. On a server where something else serves the site under it, root
removes that container and starts Glint's, on the Node that `site/.nvmrc` names:

```bash
docker rm -f glint-site && /usr/local/sbin/glint-site-start <version>
```

The site is away for a few seconds, and the front door holds requests meanwhile. Then, from a
checkout:

```bash
python3 site/scripts/check_live.py https://tryglint.dev
```

## Checking it later

```bash
ssh glint-deploy@<server> glint-site-deploy status
```

When GitHub's runners are down, `site/scripts/deploy.sh` from a maintainer's Mac works through the same
wrapper and the same lock ([site/README.md](../../site/README.md), "Deploying").
