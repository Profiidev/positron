# Positron

Positron is a self-hosted personal platform. It bundles authentication with
passwords and passkeys, an OAuth2 / OIDC provider, collaborative notes, a
NASA [Astronomy Picture of the Day](https://apod.nasa.gov/) gallery, and
user/group management behind a single SvelteKit web UI and a cross-platform
[Tauri](https://tauri.app/) app.

## Installation

### Docker

```bash
docker run \
  -p 8000:8000 \
  --name positron \
  -v positron_data:/data \
  ghcr.io/profiidev/positron/positron:latest
```

### Docker Compose

```yaml
services:
  positron:
    image: ghcr.io/profiidev/positron/positron:latest
    ports:
      - '8000:8000'
    volumes:
      - positron_data:/data
volumes:
  positron_data:
```

Once running, open `http://localhost:8000` and complete the initial setup to
create the first admin user.

### Configuration

Critical configuration is done via environment variables; everything else
(SMTP mail, OIDC SSO login, instance settings) is configured at runtime through
the UI and stored in the database but can be overridden via environment variables.

#### Server & Site

| Variable          | Description                                                                                                                                 | Default                 |
| ----------------- | ------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------- |
| `PORT`            | Port for the backend server to listen on                                                                                                    | `8000`                  |
| `SITE_URL`        | URL where the app is hosted. Important for email links and OIDC.                                                                            | `http://localhost:8000` |
| `LOG_LEVEL`       | Log level for the backend (e.g. `info`, `debug`)                                                                                            | `info`                  |
| `ALLOWED_ORIGINS` | Comma-separated CORS origins. `http://tauri.localhost`, `http://localhost:1420`, and `tauri://localhost` are always added so the app works. | -                       |

#### Database

| Variable                   | Description                                        | Default                              |
| -------------------------- | -------------------------------------------------- | ------------------------------------ |
| `DB_URL`                   | PostgreSQL or SQLite connection URL (**required**) | `sqlite:/data/positron.db?mode=rwc`¹ |
| `DATABASE_LOGGING`         | Enable SQL query logging                           | `false`                              |
| `DATABASE_MAX_CONNECTIONS` | Max pool connections (forced to `1` for SQLite)    | `20`                                 |
| `DATABASE_MIN_CONNECTIONS` | Min pool connections (forced to `1` for SQLite)    | `1`                                  |
| `DATABASE_CONNECT_TIMEOUT` | Connection timeout in seconds                      | `5`                                  |

¹ Default only set in the Docker image; the binary itself requires `DB_URL`.

#### Storage

Used for note snapshots and APOD images. Defaults to local disk; set all S3
options together to use S3-compatible object storage instead.

| Variable              | Description                                                    | Default          |
| --------------------- | -------------------------------------------------------------- | ---------------- |
| `STORAGE_PATH`        | Directory for local file storage (only used when not using S3) | `/data/storage`¹ |
| `S3_HOST`             | S3-compatible storage host URL (e.g. MinIO)                    | -                |
| `S3_ACCESS_KEY`       | Access key for S3 storage                                      | -                |
| `S3_SECRET_KEY`       | Secret key for S3 storage                                      | -                |
| `S3_REGION`           | Region for S3 storage                                          | -                |
| `S3_BUCKET`           | Bucket name for S3 storage                                     | -                |
| `S3_FORCE_PATH_STYLE` | Use path-style URLs for S3 (required for MinIO)                | `false`          |

¹ Default only set in the Docker image.

#### Authentication

| Variable                      | Description                                                                             | Default                 |
| ----------------------------- | --------------------------------------------------------------------------------------- | ----------------------- |
| `AUTH_PEPPER`                 | Secret pepper mixed into password hashes. **Set this in production.**                   | `__CENTAURUS_PEPPER__`  |
| `AUTH_ISSUER`                 | Issuer claim for issued session JWTs                                                    | `centaurus_auth`        |
| `AUTH_JWT_EXPIRATION`         | Session JWT lifetime in seconds                                                         | `2678400` (31d)         |
| `WEBAUTHN_ID`                 | Relying-party ID for passkeys (your domain, e.g. `example.com`). Required for passkeys. | Derived from `SITE_URL` |
| `WEBAUTHN_RP_ORIGIN`          | Relying-party origin for passkeys (e.g. `https://example.com`). Required for passkeys.  | Derived from `SITE_URL` |
| `WEBAUTHN_NAME`               | Relying-party display name shown during passkey registration                            | `Positron`              |
| `WEBAUTHN_ADDITIONAL_ORIGINS` | Comma-separated extra allowed passkey origins (e.g. the mobile app)                     | -                       |
| `OIDC_REFRESH_EXP`            | Lifetime of refresh tokens issued by the OIDC provider, in seconds                      | `604800` (7d)           |

#### Metrics

| Variable          | Description                                      | Default |
| ----------------- | ------------------------------------------------ | ------- |
| `METRICS_ENABLED` | Enable Prometheus metrics                        | `false` |
| `METRICS_NAME`    | Name used as the app label in Prometheus metrics | -       |
| `METRICS_PORT`    | Serve metrics on a separate port                 | -       |

#### Other

| Variable             | Description                                                         | Default |
| -------------------- | ------------------------------------------------------------------- | ------- |
| `NOTES_MAX_PER_USER` | Maximum number of notes a single user may create                    | `20`    |
| `K8S_ENABLED`        | Enable the [Kubernetes controller](#kubernetes)                     | `false` |
| `ASSETLINKS`         | JSON served at `/.well-known/assetlinks.json` for Android App Links | `{}`    |

See `backend/src/config.rs` for all configuration options.

## CLI Usage

The same `positron` binary that runs the server also exposes admin commands.
They read `DB_URL` from the environment (or `--db-url`) and operate directly on
the database, which is useful for bootstrapping or scripting.

```bash
# Inside the container, or with the binary on your PATH:
positron serve                       # run the server (default entrypoint)
positron group <subcommand>          # manage groups
positron oauth-client <subcommand>   # manage OAuth clients
positron oauth-scope <subcommand>    # manage OAuth scopes
positron oauth-policy <subcommand>   # manage OAuth policies
positron apod <subcommand>           # APOD maintenance (e.g. fix-s3)
positron crds [--apply]              # print or install the Kubernetes CRDs
```

Run any command with `--help` for its subcommands and flags, e.g.:

```bash
positron group --help
positron group create <name>
```

## Kubernetes

With `K8S_ENABLED=true` the server also runs a controller that syncs custom
resources into Positron. They cover what the CLI can create, and can be used
together with the UI. It uses the in-cluster service account or `KUBECONFIG`.

| Kind                | Purpose                                                   |
| ------------------- | --------------------------------------------------------- |
| `Group`             | Group with optional permissions                           |
| `GroupMembership`   | Adds one user (by email) to one group                     |
| `OAuthPolicy`       | Claim whose value depends on the groups of the user       |
| `OAuthScope`        | Scope with its policies                                   |
| `OAuthClient`       | OAuth client, its id and secret are written to a Secret   |
| `OAuthClientAccess` | Allows one group or one user (by email) to use one client |

See [`backend/tests/k8s-samples.yaml`](backend/tests/k8s-samples.yaml) for an example of every kind.
All of them are namespaced and are watched in all namespaces.

```bash
positron crds | kubectl apply -f -   # or: positron crds --apply
kubectl get oauthclients -A          # READY and REASON show the result
```

- **References** use the names from Positron (scopes use the scope, users the
  email). A resource with a missing reference waits for it, so the order does
  not matter.
- **The resource wins**: fields it sets are disabled in the UI, and the API
  rejects changes to them, deleting the object and regenerating its client
  secret with `423 Locked`. Changes made with the CLI are reverted within 5
  minutes. Omitted optional fields are not managed and can be edited in the UI.
  The same applies to members and client access that no resource describes.
- **Existing objects** are only taken over with `adopt: true`. Adopting a client
  replaces its secret, unless the Secret already contains the current one.
- **Deleting** a resource deletes the object in Positron, unless
  `deletionPolicy: Retain` is set. `deletionPolicy: DeleteCreated` only deletes
  objects the resource created and keeps adopted ones. A deleted `GroupMembership` or
  `OAuthClientAccess` removes the link even if it already existed in the UI. The
  admin group, its last member and the default scopes are never removed.
- **Client secrets**: the Secret is the source of truth. Delete it to generate a
  new client secret, or edit it to set your own. Changes are picked up within 5
  minutes, or immediately if the `OAuthClient` changes. The Secret is deleted
  together with its `OAuthClient`. A Secret that already exists is only used
  with the annotation `positron.profidev.io/client: <OAuthClient name>`.
- **Other random secrets** of an app, like a cookie secret, can be stored in the
  same Secret: list their keys in `secret.generate` of the `OAuthClient`.
  Existing values are never changed, and keys you remove from the list stay in
  the Secret. Deleting the Secret generates all of them again.

> [!WARNING]
> Positron does not check who created a resource. Everyone who may create or
> edit these resources in any namespace can grant themselves every permission,
> which makes them an admin of Positron. Restrict access with Kubernetes RBAC.

The service account needs `get`, `list`, `watch`, `patch` and `update` on the
resources, their `status` and `finalizers`, and `get`, `create` and `patch` on
Secrets, in all namespaces. `crds --apply` needs `get`, `list`, `watch`,
`create` and `patch` on `customresourcedefinitions`.

## Mobile / Desktop App

The `app/` directory is a [Tauri](https://tauri.app/)
application that can be used to edit notes or login via a QR code. The Android build is published to the Play Store
(`io.profidev.positron`) and points at your self-hosted instance.

## Components

The project is a Cargo + npm workspace with these parts:

- **Backend (`backend/`)** — Rust using [`axum`](https://github.com/tokio-rs/axum),
  [`sea-orm`](https://www.sea-ql.org/SeaORM/), and the shared `centaurus`
  library. Handles the API, auth, the OIDC provider, notes collaboration
  (Yjs over WebSocket), file storage, and database migrations.
- **Frontend (`frontend/`)** — a [SvelteKit](https://kit.svelte.dev/) app
  built with the node adapter and served by the backend.
- **App (`app/`)** — the Tauri app for note editing and login via QR code.

## Development

### Prerequisites

- [Docker](https://www.docker.com/) (for the dev stack)
- [Rust](https://www.rust-lang.org/) and [Node.js](https://nodejs.org/) if
  running the backend/frontend directly

A reproducible toolchain is provided via [devenv](https://devenv.sh/) /
[direnv](https://direnv.net/) — `direnv allow` loads it automatically.

### Running with Docker Compose

The included `docker-compose.yml` starts the backend (with hot reload), the
frontend dev server, a PostgreSQL database, and a Kubernetes API (k3s):

```bash
docker compose up -d
```

The services are then available at:

- **Frontend and Backend**: `http://localhost:5175` (backend at `/api`)
- **Frontend Websocket**: `http://localhost:5176` (for vite dev server)
- **PostgreSQL**: `localhost:9302` (only needed for direct database access or debugging)

### Testing the Kubernetes controller locally

The backend from Docker Compose always runs with the controller enabled and
installs the CRDs on every start. The cluster has its own kubeconfig, which the
devenv shell selects automatically:

```bash
export KUBECONFIG=$PWD/dev/k8s/kubeconfig   # only without devenv
kubectl apply -f backend/tests/k8s-samples.yaml
kubectl get oauthclients,groupmemberships
```

It only runs the Kubernetes API, pods are never started. Its state is in the
`k3s` volume. If you delete that volume, objects it created stay in the
database and need `adopt: true` to be managed again.

The `k8s_*` tests start their own cluster and only need Docker:
`cargo nextest run --features test k8s_`.
