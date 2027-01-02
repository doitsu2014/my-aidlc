# Deploy dtech-aidlc with Docker

One image holds all three binaries: `dtech-aidlc` (CLI), `dtech-aidlc-mcp` and `dtech-aidlc-web` (the dashboard and hub board, with the web UI built in). By default the container runs `dtech-aidlc-web`.

| File | What it does |
|---|---|
| `Dockerfile` | A two-stage build. Stage 1 uses `rust:1.100` and does what the CI `site` job does: it builds the site with cargo-leptos (Tailwind, wasm-bindgen and wasm-opt are pinned and checked by SHA-256), then installs the binaries. Stage 2 is `debian:bookworm-slim` running as the non-root user `aidlc` (uid 10001), with the tools the runner's sessions build and test with: build-essential, Node 18 and npm, Chromium, a Rust toolchain in `/opt/cargo` and the pinned site tools. Build with `--build-arg RUNNER_TOOLCHAIN=0` to leave them out. |
| `Dockerfile.dockerignore` | Controls what goes into the build context. Only the files the build reads are sent; `target/` and `.git/` stay out. |
| `entrypoint.sh` | Creates and registers the default hub (see below), starts `socat` on port 7421, then runs `dtech-aidlc-web --port $AIDLC_PORT --hub <hub>` (default port 7420). |
| `compose.yaml` | Runs the published image `doitsu2014/my-aidlc` with a named volume for the home dir and a bind mount for your repos. |
| `compose.build.yaml` | Added to `compose.yaml`, builds the image from this checkout instead of pulling it. |
| `release/` | The scripts of `.github/workflows/release-assets.yml`, which adds the install files to a GitHub Release. Not used by Docker. |

Published images are `linux/amd64` only. On `arm64` (for example, Apple silicon), build from source as shown below.

## Why the port mapping looks odd

`dtech-aidlc-web` listens only on `127.0.0.1`. It also rejects any request whose `Host` is not exactly `127.0.0.1:7420`, and any write whose `Origin` is not `http://127.0.0.1:7420`. This protects against DNS rebinding and CSRF. The image keeps those checks as they are:

- Inside the container, `socat` listens on `0.0.0.0:7421` and forwards to `127.0.0.1:7420`.
- On the host, compose publishes **`127.0.0.1:7420` → `7421`**. The browser opens `http://127.0.0.1:7420`, so the Host and Origin it sends are the ones the server expects.

Rules that follow from this:

- Open **`http://127.0.0.1:7420`**. `localhost:7420` returns `421 host_rejected`.
- The host port must equal the server port. To use a port other than 7420 (for example, when a local `dtech-aidlc-web` already holds it), set `AIDLC_PORT=7499` before `compose up`. Compose then passes it to both sides.
- Do not publish on `0.0.0.0`. The board can start agent sessions and, when you turn it on, open a terminal. The token is the only thing guarding it. To reach it on a server, use an SSH tunnel (see below).

## Run

Run these from the repo root:

```sh
docker compose -f deploy/compose.yaml up -d
docker compose -f deploy/compose.yaml logs aidlc      # prints the URL with #token=…
```

This pulls the newest published image. `AIDLC_VERSION=<version>` picks another one, for example a version from the [releases page](https://github.com/doitsu2014/my-aidlc/releases) without its `v`.

### Keep your settings in `deploy/.env`

Compose reads the `AIDLC_*` values at every `up`. If you leave one out later, the container comes back with the default port, hub or folder, and the board can look empty (nothing is deleted). Write the values you use to `deploy/.env` once; Compose reads that file by itself, and git ignores it:

```sh
AIDLC_PORT=7499
AIDLC_REPOS=/srv/repos
AIDLC_HUB_DIR=/repos/hubs/payments
AIDLC_HUB_NAME="Payments Hub"
```

### Build from source

Use both files. Do the same for every later command that starts the container:

```sh
docker compose -f deploy/compose.yaml -f deploy/compose.build.yaml up -d --build
```

The first build takes several minutes because it installs cargo-leptos and compiles the server and the wasm bundle. Rebuilds reuse the BuildKit cache for the cargo registry and `target/`.

To build without compose:

```sh
docker build -f deploy/Dockerfile -t dtech-aidlc .
docker run -d --name aidlc --init -p 127.0.0.1:7420:7421 \
  -v aidlc-home:/data -v "$PWD/repos":/repos dtech-aidlc
```

## State and repos

- **`/data`** is `DTECH_AIDLC_HOME`. It holds the token, the machine database `dtech-aidlc.db` (registry, saved port) and the audit trail. Keep it on a volume (`aidlc-home`), and back it up by backing up that volume.
- **`/repos`** is where repos and hubs go. Set `AIDLC_REPOS=/abs/path` before `compose up` to choose the host folder; the default is `deploy/repos/`. On Linux, files there must be writable by uid 10001 (`sudo chown -R 10001 <dir>`).

## The default hub

Every start runs `dtech-aidlc init --hub $AIDLC_HUB_DIR` and opens that hub's board, so the container always comes up with a hub. `init` only adds missing settings, so a restart changes nothing, and edits you make to the hub are kept.

| Variable | Default | Effect |
|---|---|---|
| `AIDLC_HUB_DIR` | `/repos/hub` | The hub folder (a container path). Set it to an empty value to turn off the default hub. The server then opens the only registered hub, or none. |
| `AIDLC_HUB_NAME` | the folder name | The display name, used only when the hub is first created. To rename it later, change its settings. |

```sh
AIDLC_HUB_DIR=/repos/hubs/payments AIDLC_HUB_NAME="Payments Hub" \
  docker compose -f deploy/compose.yaml up -d
```

If `/repos` is not writable by uid 10001, `init` fails and the container exits with the reason in `docker compose logs`.

A `--hub` in `command:` takes precedence over the default hub. The default hub is still created.

## Repos and more hubs

Register repos and more hubs with the CLI inside the container. The registry stores container paths, such as `/repos/app`.

```sh
c="docker compose -f deploy/compose.yaml exec"
$c -w /repos/my-app aidlc dtech-aidlc install
$c aidlc dtech-aidlc init --hub /repos/hubs/payments --name "Payments Hub"
docker compose -f deploy/compose.yaml restart aidlc    # the server picks its hub at startup
```

To pass server flags, set `command:` in `compose.yaml`, for example `["--hub", "payments"]` or `["--no-run"]`.

## On a remote server

Run compose on the server as shown above. Then, from your laptop:

```sh
ssh -N -L 7420:127.0.0.1:7420 user@server
```

Open `http://127.0.0.1:7420/…#token=…`, using the token from `docker compose logs` on the server.

## Running intents (hub runner)

The image carries `gh` and Claude Code (`claude`, pinned with the `CLAUDE_CODE_VERSION` build arg, default `stable`; it updates with the image, not at run time), so the hub runner can start sessions.

- **GitHub:** Settings → GitHub → Sign in (method A) shows a one-time code for github.com/login/device. Or use a fine-grained PAT (method B).
- **AI:** Settings → AI profiles → Add profile:
  - *Claude account (sign in)*: save, press **Sign in with Claude**, open the link, approve, paste the code back. The long-lived token is stored as the profile's key.
  - *Anthropic API key*, or *Custom endpoint* with API format *Anthropic Messages* or *OpenAI Chat Completions*: enter the base URL and key, press **Fetch models**, and pick a model per alias.
  - *Claude Code login on this machine* still works after `docker compose -f deploy/compose.yaml exec -it aidlc claude` (log in there).

The `aidlc-user` volume on `/home/aidlc` keeps the gh and Claude Code logins across restarts.

A container has no OS keychain, so the image sets `DTECH_AIDLC_SECRET_DIR=/data/secrets`: AI keys, Claude tokens and the PAT are 0600 files on the `aidlc-home` volume. Treat that volume, and its backups, as secret.

## Terminal view and the Assistant

The Assistant's chat runs on a Claude Code session in Terminal view, a shell in the browser. Terminal view is off until you turn it on with a command on the machine that runs the container:

```sh
docker compose -f deploy/compose.yaml exec aidlc dtech-aidlc terminal on      # also: off, status
```

- The shell runs **inside the container** as the user `aidlc`. Claude Code can change only what the container can reach: `/data`, `/home/aidlc` and `/repos`. `/data` holds the hub's token and secrets, so this is no protection for them.
- A restart of the container ends the terminal and what runs in it. The Assistant page then offers to reopen the session.
- If others can reach your hub, put a login in front of it first. What that login needs is in the [installation guide](../docs/installation.md#8-the-assistant-and-terminal-view).

## Upgrade

The restart ends running sessions, so upgrade when none runs. Use the same `AIDLC_*` values as before (see `deploy/.env` above).

1. Get the new `compose.yaml`: `git pull`.
2. Name the new version in `deploy/.env`, for example:

   ```sh
   AIDLC_VERSION=2.44.0
   ```

3. Start it:

   ```sh
   docker compose -f deploy/compose.yaml up -d
   ```

Always name the version. `latest` is the last one that was published, which can be older than the one you run. If the image of the version is not published, the command fails and the old container keeps running.

On `arm64`, or if you want to, build from source with both files. The version is then the one of the checkout, not the one in `deploy/.env`:

```sh
git pull && docker compose -f deploy/compose.yaml -f deploy/compose.build.yaml up -d --build
```

**First upgrade to 2.44.0:** 2.43.0 was not released. Up to 2.42.1, `compose.yaml` built the image itself. Now it pulls the published one. The service and volume names are the same, so the `/data` volume keeps the database and token.
