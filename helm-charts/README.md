# Decision Engine Helm Chart

A Helm chart for deploying the Decision Engine with PostgreSQL and Redis support on Kubernetes.

## Introduction

This chart bootstraps a [Decision Engine](https://github.com/juspay/decision-engine) deployment on a Kubernetes cluster using the Helm package manager. It optionally deploys a PostgreSQL and Redis instance using the Bitnami charts as dependencies, and a single-node Kafka and ClickHouse for analytics.

## Prerequisites

- Kubernetes 1.23+
- Helm 3.2.0+
- PV provisioner support in the underlying infrastructure (if persistence is needed)

## Required Secrets

The application refuses to start on the placeholder admin secret and JWT signing key in its shipped config. Each one comes from the first of these that is set:

| Source | When to use |
|---|---|
| `extraEnvVars` (`DECISION_ENGINE__ADMIN_SECRET__SECRET`, `DECISION_ENGINE__USER_AUTH__JWT_SECRET`) | Values already managed elsewhere, such as KMS-encrypted ones |
| `decisionEngine.secrets.existingSecret` | A Secret you create, with the keys `admin-secret`, `jwt-secret` and `hyperswitch-api-key` (the last may be empty) |
| `decisionEngine.secrets.adminSecret` / `jwtSecret` | Plain values. They end up in your values files and the Helm release history |
| Nothing set | The chart generates a random value into `<release>-decision-engine-secrets` |

The generated values are read back from the cluster on `helm upgrade`, so they survive it. That
read uses `lookup`, which returns nothing under `helm template` or Argo CD, so there a new value is
generated on every render, signing users out and breaking admin callers. Deploy that way with
`existingSecret`, the plain values or `extraEnvVars`.

With `decisionEngine.secrets.secretsManager` set to a KMS, the server decrypts every secret at boot,
including the database password and the Hyperswitch API key. Generated and empty values cannot be
decrypted, so the chart refuses to render until the admin secret, JWT secret and API key come as
ciphertext from one of the sources above. The database password has to be ciphertext as well, which
the bundled PostgreSQL cannot use, so KMS mode needs an external database.

Read a generated admin secret back for `x-admin-secret` calls:

```bash
kubectl get secret <release>-decision-engine-secrets -o jsonpath='{.data.admin-secret}' | base64 -d
```

The chart's Secret holds only the keys the container reads from it, and is not created when `extraEnvVars` supplies all of them.

## Installing the Chart

### Option 1: Using the Install Script (Recommended)

The easiest way to install the chart is using the provided install script:

```bash
cd helm-charts
./install.sh
```

By default, this will install the chart with the release name `my-release`. You can specify a different release name or custom values file:

```bash
# Install with a custom release name
./install.sh --name custom-release

# Install with custom values
./install.sh --values values-postgresql.yaml

# Both custom name and values
./install.sh --name custom-release --values values-postgresql.yaml
```

Run `./install.sh --help` for more information.

### Option 2: Manual Installation

If you prefer to install manually, you need to build the dependencies first:

```bash
# Add the bitnami repo for dependencies
helm repo add bitnami https://charts.bitnami.com/bitnami

# Update helm repositories
helm repo update

# Build the dependencies
helm dependency build
```

Then, to install the chart with the release name `my-release`:

```bash
# Install the chart
helm install my-release .
```

To pin a specific on-prem image version (for example `nightly-2026.12.09`):

```bash
helm install my-release . \
  --set image.repository=ghcr.io/juspay/decision-engine/postgres \
  --set image.version=nightly-2026.12.09 \
  --set image.pullPolicy=Always
```

To use an internal/private registry:

```bash
helm install my-release . \
  --set image.repository=<your-registry>/decision-engine/postgres \
  --set image.version=<your-tag> \
  --set image.pullPolicy=IfNotPresent
```

The command deploys Decision Engine on the Kubernetes cluster with the default configuration. The [Parameters](#parameters) section lists the parameters that can be configured during installation.

## Uninstalling the Chart

To uninstall/delete the `my-release` deployment:

```bash
helm delete my-release
```

## Configuration model

The ConfigMap mounted at `/local/config/development.toml` is the repository's own
`config/development.toml`, symlinked into the chart, so it always matches the source tree it ships
with. It keeps its `localhost` defaults; everything that differs per deployment - database and Redis
hosts, credentials, bind addresses, log level, rate limits, cache, analytics - is overridden with
`DECISION_ENGINE__<section>__<key>` environment variables on the container (the application reads
them with prefix `DECISION_ENGINE` and separator `__`, see `src/config.rs`).

Two consequences worth knowing:

- Reading the ConfigMap alone will show `pg_host = "localhost"`. Check the container's environment
  to see what the pod actually connects to:
  `kubectl get deploy <release>-decision-engine -o jsonpath='{.spec.template.spec.containers[0].env}'`
- Adding a new knob means adding the corresponding env var in `templates/deployment.yaml`; the
  config file is not templated.

Metrics use OTLP/gRPC export, not a Prometheus HTTP port. Set
`decisionEngine.telemetry.metricsEnabled=true` and point
`decisionEngine.telemetry.otelExporterOtlpEndpoint` at a collector reachable from the pod.
`otelExporterOtlpTimeout` is in milliseconds. By default export is disabled.

To check an install, `GET /health/diagnostics` with an `x-tenant-id: public` header reports the real
database connection, read, write and delete status.

For MySQL, pass `-f helm-charts/values-mysql.yaml`: it selects the MySQL application image instead of
the chart's PostgreSQL image, disables the PostgreSQL migration Job and enables the MySQL Job. The
MySQL Job applies the pinned SQL scripts listed in `dbMigration.mysql.scriptUrls`.

The optional `routingConfig` post-install/post-upgrade Job remains disabled by default. To enable it,
provide `routingConfig.image.repository` and `routingConfig.image.tag` for an image containing the
script in `routingConfig.command` (by default, `run_setup.sh`). The chart does not ship this script;
`routingConfig.configVolume`, when enabled, is an empty volume and does not provide it either.

## Dashboard

The dashboard is `website/dist` - the bundle is committed to the repository, so it ships already
built inside the release tarball. An init container unpacks it into a volume and nginx serves it
under `/decision-engine/`, forwarding `/decision-engine/api/` to the Decision Engine service and
stripping the prefix on the way. Both halves matter: the bundle calls the API on its own origin
(`website/src/lib/api.ts`) and the application has no CORS layer, so the two have to answer on one
hostname.

The dashboard is deployed by default. To leave it out:

```bash
helm upgrade --install my-release ./helm-charts --set dashboard.enabled=false
```

Nothing is built and no dashboard image is pulled. The assets come from the tag in `image.version`,
so they always match the Decision Engine the same release runs. The fetch needs egress to the source
host - `source.repoUrl`, or a full `dashboard.assets.sourceUrl` for a mirror - and repeats whenever
the pod is replaced, which is a few seconds and a 3 MB download. A pod whose tag has no
`website/dist` fails the init container with a clear message rather than serving an empty site.

With `dashboard.ingress.enabled`, the chart's Ingress gets a single `/decision-engine` rule pointing
at the dashboard service. API calls ride through it, so the Decision Engine needs no public rule of
its own for the dashboard to work.

### Hosting the assets yourself

To serve the bundle from S3, a CDN or any other host instead, set `dashboard.enabled=false` and
route it there. The one thing to get right is that the bundle calls the API on its own origin, so
whatever fronts the assets has to forward `/decision-engine/api/` to the Decision Engine service -
a CloudFront behavior, an Ingress rule, whatever your edge uses. Serving the files alone leaves a
dashboard that loads and then fails every request.

`/decision-engine/` is baked into the bundle's asset URLs at build time (`website/vite.config.ts`),
so `dashboard.basePath` describes where the assets expect to be served rather than moving them.

| Name                                     | Description                                                | Value           |
|------------------------------------------|------------------------------------------------------------|-----------------|
| `dashboard.enabled`                      | Deploy the dashboard                                       | `true`          |
| `dashboard.replicaCount`                 | Number of dashboard replicas                               | `1`             |
| `dashboard.assets.image.repository`      | Image that fetches and unpacks the assets                  | `public.ecr.aws/docker/library/alpine` |
| `dashboard.assets.image.tag`             | Fetch image tag                                            | `3.20`          |
| `dashboard.assets.refs`                  | Git reference kind: `tags` or `heads`                      | `tags`          |
| `dashboard.assets.sourceRef`             | Git reference to take assets from. Defaults to `image.version` | `""`        |
| `dashboard.assets.sourceUrl`             | Full tarball URL. Defaults to `source.repoUrl` plus the reference | `""`     |
| `dashboard.assets.resources`             | Resources for the fetch container                          | 50m / 64Mi      |
| `dashboard.nginx.repository`             | Image serving the assets. Must run as non-root             | `nginxinc/nginx-unprivileged` |
| `dashboard.nginx.tag`                    | nginx image tag                                            | `alpine`        |
| `dashboard.nginx.securityContext`        | Overrides `securityContext` for the nginx container        | `runAsUser: 101, runAsGroup: 101` |
| `dashboard.service.port`                 | Dashboard service port                                     | `80`            |
| `dashboard.containerPort`                | Port nginx listens on inside the container                 | `8080`          |
| `dashboard.basePath`                     | Path the bundle is served from. Fixed by the build         | `/decision-engine/` |
| `dashboard.apiBasePath`                  | Path prefix proxied to the Decision Engine                 | `/decision-engine/api` |
| `dashboard.proxyReadTimeout`             | Upstream read timeout for proxied API calls                | `60s`           |
| `dashboard.ingress.enabled`              | Add the `basePath` rule to the chart's Ingress             | `true`          |

## Parameters

### Common parameters

| Name                | Description                                                                           | Value           |
|---------------------|---------------------------------------------------------------------------------------|-----------------|
| `replicaCount`      | Number of Decision Engine replicas                                                    | `1`             |
| `terminationGracePeriodSeconds` | Seconds Kubernetes waits after SIGTERM before SIGKILL; must exceed the app's drain delay + shutdown timeout + 5s | `35` |
| `resources` | Decision Engine container resources; the HPA needs `requests.cpu` (and `requests.memory` for the memory target) | `requests: {cpu: 400m, memory: 400Mi}` |
| `autoscaling.enabled` | Create an HPA for the Decision Engine deployment; the HPA then owns the replica count and `replicaCount` is ignored | `false` |
| `autoscaling.minReplicas` | HPA minimum replicas | `2` |
| `autoscaling.maxReplicas` | HPA maximum replicas | `4` |
| `autoscaling.targetCPUUtilizationPercentage` | Average CPU utilization (of requests) the HPA scales to | `80` |
| `autoscaling.targetMemoryUtilizationPercentage` | Average memory utilization the HPA scales to; unset means CPU only | unset |
| `image.repository`  | Decision Engine image repository                                                      | `ghcr.io/juspay/decision-engine/postgres` |
| `image.version`         | Decision Engine image tag. Also the git tag the migration Job pulls migrations from, so keep it on a published tag such as a nightly `nightly-YYYY.MM.DD` | `nightly-2026.12.09` |
| `image.pullPolicy`  | Decision Engine image pull policy                                                     | `Always`        |
| `imagePullSecrets`  | Image pull secrets                                                                    | `[]`            |
| `nameOverride`      | Override the name of the chart                                                        | `""`            |
| `fullnameOverride`  | Override the full name of the application                                             | `""`            |
| `securityContext`   | Container security context for decision-engine, groovy-runner and the migration jobs (non-root, no privilege escalation, all capabilities dropped) | see `values.yaml` |
| `initContainers.securityContext` | Security context for the busybox wait-for init containers (runs as `nobody`) | see `values.yaml` |

### Decision Engine Configuration

| Name                                       | Description                                                | Value           |
|--------------------------------------------|------------------------------------------------------------|-----------------|
| `decisionEngine.useMySQL`                  | Use MySQL instead of PostgreSQL                            | `false`         |
| `decisionEngine.usePostgreSQL`             | Use PostgreSQL                                             | `true`          |
| `decisionEngine.useRedis`                  | Use Redis                                                  | `true`          |
| `decisionEngine.logging.level`             | Logging level                                              | `"INFO"`        |
| `decisionEngine.logging.format`            | Logging format                                             | `"default"`     |
| `decisionEngine.telemetry.metricsEnabled`  | Export metrics over OTLP/gRPC                              | `false`         |
| `decisionEngine.telemetry.ignoreErrors`    | Continue if the exporter cannot be built                  | `true`          |
| `decisionEngine.telemetry.otelExporterOtlpEndpoint` | Collector OTLP/gRPC endpoint                      | `"http://otel-collector:4317"` |
| `decisionEngine.telemetry.otelExporterOtlpTimeout` | Export timeout in milliseconds                    | `10000`         |
| `decisionEngine.server.host`               | Server host                                                | `"0.0.0.0"`     |
| `decisionEngine.server.port`               | Server port                                                | `8080`          |
| `decisionEngine.rateLimit.requestCount`    | Rate limit request count                                   | `1`             |
| `decisionEngine.rateLimit.duration`        | Rate limit duration                                        | `60`            |
| `decisionEngine.cache.tti`                 | Cache TTI in seconds                                       | `7200`          |
| `decisionEngine.cache.maxCapacity`         | Cache maximum capacity                                     | `5000`          |
| `decisionEngine.secrets.openRouterPrivateKey` | Open Router private key                                  | `""`            |
| `decisionEngine.secrets.adminSecret`       | Admin secret for `x-admin-secret` calls. Empty generates a random one. See [Required Secrets](#required-secrets) | `""` |
| `decisionEngine.secrets.jwtSecret`         | JWT signing secret. Empty generates a random one | `""` |
| `decisionEngine.secrets.existingSecret`    | Secret with the keys `admin-secret`, `jwt-secret` and `hyperswitch-api-key` (may be empty). When set the chart creates no Secret | `""` |
| `decisionEngine.hyperswitchService.apiKey` | Hyperswitch API key for BIN enrichment on the routing path and the GSM lookup. Empty skips every call to Hyperswitch | `""` |
| `decisionEngine.hyperswitchService.baseUrl` | Hyperswitch base URL including `/api`. Empty keeps the config file value | `""` |
| `decisionEngine.hyperswitchService.tenantId` | Tenant sent to Hyperswitch in `x-tenant-id`. Empty keeps the config file value | `""` |
| `decisionEngine.secrets.secretsManager`    | Secrets manager                                            | `"no_encryption"` |
| `decisionEngine.secrets.awsKms.keyId`      | AWS KMS key ID. Only sent when `secretsManager` is not `no_encryption` | `""`            |
| `decisionEngine.secrets.awsKms.region`     | AWS KMS region. Only sent when `secretsManager` is not `no_encryption` | `""`            |
| `decisionEngine.apiClient.clientIdleTimeout` | API client idle timeout                                  | `90`            |
| `decisionEngine.apiClient.poolMaxIdlePerHost` | API client pool max idle per host                       | `10`            |
| `decisionEngine.apiClient.identity`        | API client identity                                        | `""`            |
| `decisionEngine.server.allowPlaceholderSecrets` | Let the app boot on the shipped placeholder admin and JWT secrets. Local runs only | `false` |
| `decisionEngine.securityContext`           | Overrides `securityContext` key by key for this container (an explicit `false` wins) | `runAsUser: 10001, runAsGroup: 10001` |

### PostgreSQL Configuration

| Name                              | Description                                                | Value           |
|-----------------------------------|------------------------------------------------------------|-----------------|
| `postgresql.enabled`              | Deploy the Bitnami PostgreSQL sub-chart                    | `true`          |
| `postgresql.hostname`             | Existing PostgreSQL host, used when the sub-chart is disabled | `""`         |
| `postgresql.port`                 | PostgreSQL port                                            | `5432`          |
| `postgresql.schema`               | Schema for the tables, created by the migration Job. Empty uses `public` | `""` |
| `postgresql.image.repository`     | Bitnami's free images now live under `bitnamilegacy`       | `bitnamilegacy/postgresql` |
| `postgresql.image.tag`            | PostgreSQL image tag                                       | `16.1.0-debian-11-r18` |
| `postgresql.auth.username`        | PostgreSQL username                                        | `"db_user"`     |
| `postgresql.auth.password`        | PostgreSQL password                                        | `"db_pass"`     |
| `postgresql.auth.database`        | PostgreSQL database name                                   | `"decision_engine_db"` |
| `postgresql.primary.persistence.enabled` | Enable PostgreSQL persistence                       | `true`          |
| `postgresql.primary.persistence.size` | PostgreSQL PVC size                                    | `8Gi`           |

### Redis Configuration

| Name                           | Description                                                | Value           |
|--------------------------------|------------------------------------------------------------|-----------------|
| `redis.enabled`                | Deploy the Bitnami Redis sub-chart                         | `true`          |
| `redis.hostname`               | Existing Redis host, used when the sub-chart is disabled   | `""`            |
| `redis.port`                   | Redis port                                                 | `6379`          |
| `redis.image.repository`       | Bitnami's free images now live under `bitnamilegacy`       | `bitnamilegacy/redis` |
| `redis.image.tag`              | Redis image tag                                            | `7.2.3-debian-11-r2` |
| `redis.auth.enabled`           | Enable Redis authentication                                | `false`         |
| `redis.master.persistence.enabled` | Enable Redis persistence                               | `true`          |
| `redis.master.persistence.size` | Redis PVC size                                            | `8Gi`           |
| `redis.replica.replicaCount`   | Redis replica count                                        | `1`             |
| `redis.replica.persistence.enabled` | Enable Redis replica persistence                      | `true`          |
| `redis.replica.persistence.size` | Redis replica PVC size                                   | `8Gi`           |

### Analytics Configuration

Analytics needs Kafka and ClickHouse. Point the chart at existing servers, or set `kafka.enabled`
and `clickhouse.enabled` to deploy a single node of each with the release, as docker-compose runs them.
Both are off by default, and so is `analytics.enabled`.

```bash
helm upgrade --install my-release ./helm-charts \
  --set analytics.enabled=true --set kafka.enabled=true --set clickhouse.enabled=true
```

The server keeps analytics off until it restarts if Kafka is down when it starts, so the pod waits
for Kafka first. With the chart's Kafka it also creates the two topics. Set
`analytics.kafka.topics.create=true` to create them on an existing Kafka as well.

With the chart's ClickHouse, a post-install/post-upgrade Job creates the database and runs
`clickhouse/scripts` from the source tarball at `image.version`, the same scripts docker-compose runs.
They are safe to run on every upgrade and keep the stored events. Set
`analytics.clickhouse.bootstrap.enabled=true` to run them on an existing ClickHouse as well. It stays
off there by default, as such a schema is usually managed elsewhere.

| Name | Description | Value |
|------|-------------|-------|
| `analytics.enabled` | Enable analytics config in the Decision Engine deployment | `false` |
| `analytics.kafka.brokers` | Kafka brokers for the server, unused with `kafka.enabled` | `"kafka:19092"` |
| `analytics.kafka.apiTopic` | Raw API event topic | `"decision-engine.analytics.api.v1"` |
| `analytics.kafka.domainTopic` | Domain analytics event topic | `"decision-engine.analytics.domain.v1"` |
| `analytics.kafka.topics.create` | Create both topics on an existing Kafka before the pod starts, with `kafka.image`. Always on with `kafka.enabled` | `false` |
| `analytics.kafka.topics.partitions` | Partitions of each topic | `4` |
| `analytics.kafka.topics.replicationFactor` | Replication factor of each topic | `1` |
| `analytics.clickhouse.host` | ClickHouse host, unused with `clickhouse.enabled` | `"clickhouse"` |
| `analytics.clickhouse.httpPort` | ClickHouse HTTP port used by readers | `8123` |
| `analytics.clickhouse.nativePort` | ClickHouse native port used by init jobs | `9000` |
| `analytics.clickhouse.database` | ClickHouse analytics database | `"decision_engine_analytics"` |
| `analytics.clickhouse.user` | ClickHouse user | `"decision_engine"` |
| `analytics.clickhouse.password` | ClickHouse password | `"decision_engine"` |
| `analytics.clickhouse.kafkaBrokerList` | Kafka brokers as ClickHouse reaches them, unused with `kafka.enabled` | `"kafka:19092"` |
| `analytics.clickhouse.apiConsumerGroup` | ClickHouse consumer group for the API topic | `"decision-engine-analytics-api-v1"` |
| `analytics.clickhouse.domainConsumerGroup` | ClickHouse consumer group for the domain topic | `"decision-engine-analytics-domain-v1"` |
| `analytics.clickhouse.bootstrap.enabled` | Create the schema on an existing ClickHouse. Always on with `clickhouse.enabled` | `false` |

The chart's own Kafka and ClickHouse replace `analytics.kafka.brokers`, `analytics.clickhouse.host`
and `analytics.clickhouse.kafkaBrokerList`. ClickHouse takes its database, user, password and ports
from `analytics.clickhouse`. Both run as non-root and keep their data on a PVC.

| Name | Description | Value |
|------|-------------|-------|
| `kafka.enabled` | Deploy a single-node Kafka (KRaft) with the release | `false` |
| `kafka.image.repository` | Kafka image, also used to create the topics | `apache/kafka` |
| `kafka.image.tag` | Kafka image tag | `"3.8.1"` |
| `kafka.port` | Kafka port | `9092` |
| `kafka.heapOpts` | JVM heap, as `KAFKA_HEAP_OPTS` | `"-Xms512m -Xmx512m"` |
| `kafka.persistence.enabled` | Keep Kafka data on a PVC, `emptyDir` otherwise | `true` |
| `kafka.persistence.size` | Kafka PVC size | `8Gi` |
| `kafka.persistence.storageClass` | Kafka PVC storage class | `""` |
| `kafka.resources` | Kafka resources | `{}` |
| `kafka.securityContext` | Kafka container securityContext, merged with `securityContext` | `{runAsUser: 1000, runAsGroup: 1000}` |
| `kafka.podSecurityContext` | Kafka pod securityContext, merged with `podSecurityContext` | `{fsGroup: 1000}` |
| `kafka.nodeSelector` | Kafka nodeSelector, `nodeSelector` when empty | `{}` |
| `clickhouse.enabled` | Deploy a single-node ClickHouse with the release | `false` |
| `clickhouse.image.repository` | ClickHouse image | `clickhouse/clickhouse-server` |
| `clickhouse.image.tag` | ClickHouse image tag | `"26.1"` |
| `clickhouse.persistence.enabled` | Keep ClickHouse data on a PVC, `emptyDir` otherwise | `true` |
| `clickhouse.persistence.size` | ClickHouse PVC size | `8Gi` |
| `clickhouse.persistence.storageClass` | ClickHouse PVC storage class | `""` |
| `clickhouse.resources` | ClickHouse resources | `{}` |
| `clickhouse.securityContext` | ClickHouse container securityContext, merged with `securityContext` | `{runAsUser: 101, runAsGroup: 101}` |
| `clickhouse.podSecurityContext` | ClickHouse pod securityContext, merged with `podSecurityContext` | `{fsGroup: 101}` |
| `clickhouse.nodeSelector` | ClickHouse nodeSelector, `nodeSelector` when empty | `{}` |

### Groovy Runner Configuration

| Name                                    | Description                                                | Value           |
|-----------------------------------------|------------------------------------------------------------|-----------------|
| `groovyRunner.enabled`                  | Deploy the Groovy Runner. When false, the Decision Engine no longer waits for it or gets its host and token, and merchants that use priority logic scripts fall back to the default priority | `true` |
| `groovyRunner.image.repository`         | Groovy Runner image repository                             | `"ghcr.io/juspay/decision-engine/groovy-runner"` |
| `groovyRunner.image.version`                | Groovy Runner image tag                                    | `"nightly-2026.12.09"` |
| `groovyRunner.image.pullPolicy`         | Groovy Runner image pull policy                            | `"Always"`      |
| `groovyRunner.service.port`             | Groovy Runner service port                                 | `8085`          |
| `groovyRunner.resources`                | Groovy Runner resources                                    | `{}`            |
| `groovyRunner.healthcheck.enabled`      | Enable Groovy Runner health checks                         | `true`          |
| `groovyRunner.healthcheck.path`         | Groovy Runner health check path                            | `"/health"`     |
| `groovyRunner.healthcheck.initialDelaySeconds` | Groovy Runner health check initial delay            | `10`            |
| `groovyRunner.healthcheck.periodSeconds` | Groovy Runner health check period                         | `5`             |
| `groovyRunner.healthcheck.timeoutSeconds` | Groovy Runner health check timeout                       | `5`             |
| `groovyRunner.healthcheck.failureThreshold` | Groovy Runner health check failure threshold           | `5`             |
| `groovyRunner.securityContext`          | Overrides `securityContext` key by key for this container (an explicit `false` wins) | `runAsUser: 1000, runAsGroup: 1000, readOnlyRootFilesystem: true` |
| `groovyRunner.networkPolicy.enabled`    | Allow ingress to the runner only from decision-engine pods and close its egress | `true` |
| `groovyRunner.networkPolicy.extraIngress` | Additional ingress rules for the runner                  | `[]`            |
| `groovyRunner.networkPolicy.extraEgress` | Egress rules for the runner (e.g. a service-mesh sidecar's control plane) | `[]` |
| `groovyRunner.auth.existingSecret`      | Secret holding the token the runner requires from decision-engine; empty creates one with a random token, kept across upgrades | `""` |
| `groovyRunner.auth.existingSecretKey`   | Key of the token in `groovyRunner.auth.existingSecret`     | `"token"`       |

### Database Migration Configuration

The migration Job is a post-install/post-upgrade hook. It downloads the release tarball for
`dbMigration.version` (defaulting to `image.version`), installs `diesel_cli` from the upstream
installer and runs the Diesel migrations. Budget several minutes for it, and note that it runs
again on every `helm upgrade` unless you pass `--no-hooks` or set `dbMigration.enabled=false`.

| Name                                      | Description                                                | Value           |
|-------------------------------------------|------------------------------------------------------------|-----------------|
| `source.repoUrl`                          | Base URL the source tarball is fetched from                | `https://github.com/juspay/decision-engine` |
| `dbMigration.sourceUrl`                   | Full tarball URL. Defaults to `source.repoUrl` plus the reference | `""`      |
| `dbMigration.enabled`                     | Run the migration Job                                      | `true`          |
| `dbMigration.refs`                        | Git reference kind the migrations come from: `tags` or `heads` | `tags`      |
| `dbMigration.version`                     | Git reference to fetch. Defaults to `image.version`        | `""`            |
| `dbMigration.postgresql.enabled`          | Run the PostgreSQL migration Job                           | `true`          |
| `dbMigration.postgresql.image.registry`   | Registry of the migration base image                       | `docker.io`     |
| `dbMigration.postgresql.image.repository` | Base image for the Job. Needs `bash`, `apt-get` and network access | `debian:trixie-slim` |
| `dbMigration.postgresql.image.pullPolicy` | Migration image pull policy                                | `"IfNotPresent"` |
| `dbMigration.postgresql.migrations.path`  | Migration directory inside the source tree                 | `"migrations_pg"` |
| `dbMigration.postgresql.dieselInstaller`  | Installer used to place `diesel_cli` in the Job            | diesel `v2.4.1` release installer |
| `dbMigration.postgresql.securityContext`  | Overrides `securityContext` for the migration container. Root with only the capabilities apt-get and dpkg need | `runAsUser: 0`, caps `CHOWN DAC_OVERRIDE FOWNER SETUID SETGID` |
| `dbMigration.mysql.enabled`               | Run the MySQL migration Job                                | `false`         |
| `dbMigration.mysql.image.repository`      | MySQL migration image. Must ship the `mysql` client and `curl` | `mysql` |
| `dbMigration.mysql.image.tag`             | MySQL migration image tag                                  | `"8.4"`         |
| `dbMigration.mysql.securityContext`       | Overrides `securityContext` for the MySQL migration container | `runAsUser: 999, runAsGroup: 999` |
| `dbMigration.mysql.scriptUrls`            | SQL files applied by the MySQL migration Job, in order     | three upstream URLs |

### Routing Config Configuration

| Name                                     | Description                                                | Value           |
|------------------------------------------|------------------------------------------------------------|-----------------|
| `routingConfig.enabled`                  | Run the routing config Job                                 | `false`         |
| `routingConfig.image.repository`         | Image that contains the script in `routingConfig.command`. Required when enabled | `""` |
| `routingConfig.image.tag`                | Tag of that image. Required when enabled                   | `""`            |
| `routingConfig.image.pullPolicy`         | Routing config image pull policy                           | `IfNotPresent`  |
| `routingConfig.command`                  | Command the Job runs                                       | `["bash", "run_setup.sh"]` |
| `routingConfig.configVolume.enabled`     | Mount an empty volume at `routingConfig.configVolume.mountPath` | `false`    |
| `routingConfig.configVolume.mountPath`   | Mount path of that volume                                  | `/app`          |

## Examples

### Using with External PostgreSQL

```yaml
# values.yaml
decisionEngine:
  usePostgreSQL: true
  useRedis: true

postgresql:
  enabled: false
  hostname: "external-postgres-host"
  auth:
    username: "external_user"
    password: "external_password"
    database: "external_db"

redis:
  enabled: true
```

### Using with External Redis

```yaml
# values.yaml
decisionEngine:
  usePostgreSQL: true
  useRedis: true

postgresql:
  enabled: true

redis:
  enabled: false
  hostname: "external-redis-host"
```

### Using External Kafka And ClickHouse Analytics

```yaml
analytics:
  enabled: true
  kafka:
    brokers: "kafka-bootstrap.analytics.svc.cluster.local:9092"
    apiTopic: "decision-engine.analytics.api.v1"
    domainTopic: "decision-engine.analytics.domain.v1"
  clickhouse:
    host: "clickhouse.analytics.svc.cluster.local"
    httpPort: 8123
    nativePort: 9000
    database: "decision_engine_analytics"
    user: "decision_engine"
    password: "<from-secret>"
```

## Upgrading

### To 0.2.0

- The bundled sub-charts move to versions that still have free images: postgresql `15.5.38`
  (PostgreSQL 16.1) and redis `18.6.1` (Redis 7.2), on `bitnamilegacy/*`. A release installed from an
  earlier chart with the bundled databases and persistent volumes has data written by a newer major
  version, which these images cannot open. Move that data first or point `postgresql.hostname` and
  `redis.hostname` at the existing servers.
- `bitnamilegacy/*` images are frozen and receive no security updates. Use your own PostgreSQL and
  Redis for anything beyond evaluation.
- The ClickHouse scripts no longer drop the data tables. A later change to their columns is not
  picked up by `CREATE TABLE IF NOT EXISTS`, so the old table is dropped by hand before the upgrade.
  For the new `035_cost_model.sh`, drop `cost_daily_stats`, `cost_bin_product`, `cost_fee_model` and
  `cost_fee_model_segment`, then re-ingest the settlement reports.

### To 1.0.0

This is the first stable release of the chart.

## Notes

- The chart deploys the Decision Engine with PostgreSQL and Redis by default
- Database migrations are run as Kubernetes Jobs during Helm install/upgrade
- The Groovy Runner runs priority logic scripts. With `groovyRunner.enabled=false` the Decision Engine still runs, and merchants using those scripts fall back to the default priority
