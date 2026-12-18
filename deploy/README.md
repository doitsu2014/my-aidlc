# Deploy dtech-aidlc with Docker

One image holds all three binaries: `dtech-aidlc` (CLI), `dtech-aidlc-mcp` and `dtech-aidlc-web` (the dashboard and hub board, with the web UI built in). By default the container runs `dtech-aidlc-web`.

| File | What it does |
|---|---|
| `Dockerfile` | A two-stage build. Stage 1 uses `rust:1.100` and does what the CI `site` job does: it builds the site with cargo-leptos (Tailwind, wasm-bindgen and wasm-opt are pinned and checked by SHA-256), then installs the binaries. Stage 2 is `debian:bookworm-slim` running as the non-root user `aidlc` (uid 10001). |
| `Dockerfile.dockerignore` | Controls what goes into the build context. Only the files the build reads are sent; `target/` and `.git/` stay out. |
| `entrypoint.sh` | Creates and registers the default hub (see below), starts `socat` on port 7421, then runs `dtech-aidlc-web --port $AIDLC_PORT --hub <hub>` (default port 7420). |
| `compose.yaml` | Runs the service with a named volume for the home dir and a bind mount for your repos. |

The image builds for `linux/amd64` and `linux/arm64`.

## Why the port mapping looks odd

`dtech-aidlc-web` listens only on `127.0.0.1`. It also rejects any request whose `Host` is not exactly `127.0.0.1:7420`, and any write whose `Origin` is not `http://127.0.0.1:7420`. This protects against DNS rebinding and CSRF. The image keeps those checks as they are:

- Inside the container, `socat` listens on `0.0.0.0:7421` and forwards to `127.0.0.1:7420`.
- On the host, compose publishes **`127.0.0.1:7420` → `7421`**. The browser opens `http://127.0.0.1:7420`, so the Host and Origin it sends are the ones the server expects.

Rules that follow from this:

- Open **`http://127.0.0.1:7420`**. `localhost:7420` returns `421 host_rejected`.
- The host port must equal the server port. To use a port other than 7420 (for example, when a local `dtech-aidlc-web` already holds it), set `AIDLC_PORT=7499` before `compose up`. Compose then passes it to both sides.
- Do not publish on `0.0.0.0`. The board can start agent sessions, and the token is the only thing guarding it. To reach it on a server, use an SSH tunnel (see below).

## Build and run

Run these from the repo root:

```sh
docker compose -f deploy/compose.yaml up -d --build
docker compose -f deploy/compose.yaml logs aidlc      # prints the URL with #token=…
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

## Running intents (hub runner) — not in the base image

The image has no `claude` and no `gh`, so it covers the dashboard, the board, approvals and the CLI. To let the hub runner start sessions, build a derived image. This sketch has not been tested:

```dockerfile
FROM dtech-aidlc
USER root
RUN apt-get update && apt-get install -y --no-install-recommends curl gh && rm -rf /var/lib/apt/lists/*
USER aidlc
RUN curl -fsSL https://claude.ai/install.sh | bash
ENV PATH=/home/aidlc/.local/bin:$PATH
```

Then log in once with `exec -it aidlc claude` and `exec -it aidlc gh auth login`. Mount `/home/aidlc` on a volume so the logins survive a restart.

A container has no OS keychain (Secret Service). Only the `machine` AI profile and GitHub method A work. `apikey`/`endpoint` profiles and a PAT (method B) are blocked with a clear reason (see `docs/runbook.md`).

## Upgrade

```sh
git pull && docker compose -f deploy/compose.yaml up -d --build
```

The `/data` volume keeps the database and token across upgrades.
