{{/*
Expand the name of the chart.
*/}}
{{- define "decision-engine.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Create a default fully qualified app name.
We truncate at 63 chars because some Kubernetes name fields are limited to this (by the DNS naming spec).
If release name contains chart name it will be used as a full name.
*/}}
{{- define "decision-engine.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Create chart name and version as used by the chart label.
*/}}
{{- define "decision-engine.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels
*/}}
{{- define "decision-engine.labels" -}}
helm.sh/chart: {{ include "decision-engine.chart" . }}
{{ include "decision-engine.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{/*
Selector labels
*/}}
{{- define "decision-engine.selectorLabels" -}}
app.kubernetes.io/name: {{ include "decision-engine.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
Create the name of the service account to use
*/}}
{{- define "decision-engine.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "decision-engine.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/*
Create the name for the Groovy Runner
*/}}
{{- define "decision-engine.groovyRunnerName" -}}
{{- printf "%s-groovy-runner" (include "decision-engine.fullname" .) }}
{{- end }}

{{/*
Create the name for the Dashboard
*/}}
{{- define "decision-engine.dashboardName" -}}
{{- printf "%s-dashboard" (include "decision-engine.fullname" .) }}
{{- end }}

{{/*
Git reference the dashboard is built from. Defaults to the image tag, which is a released tag.
*/}}
{{- define "decision-engine.dashboardSourceRef" -}}
{{- .Values.dashboard.assets.sourceRef | default .Values.image.version | default .Chart.AppVersion }}
{{- end }}

{{/*
Tarball URL the dashboard is built from.
*/}}
{{- define "decision-engine.dashboardSourceUrl" -}}
{{- if .Values.dashboard.assets.sourceUrl }}
{{- .Values.dashboard.assets.sourceUrl }}
{{- else }}
{{- printf "%s/archive/refs/%s/%s.tar.gz" (trimSuffix "/" .Values.source.repoUrl) .Values.dashboard.assets.refs (include "decision-engine.dashboardSourceRef" .) }}
{{- end }}
{{- end }}

{{/*
Tarball URL the migration Job runs against.
*/}}
{{- define "decision-engine.migrationSourceUrl" -}}
{{- if .Values.dbMigration.sourceUrl }}
{{- .Values.dbMigration.sourceUrl }}
{{- else }}
{{- printf "%s/archive/refs/%s/%s.tar.gz" (trimSuffix "/" .Values.source.repoUrl) .Values.dbMigration.refs (.Values.dbMigration.version | default .Values.image.version) }}
{{- end }}
{{- end }}

{{/*
The Secret holding the admin secret, the JWT signing secret and the Hyperswitch API key
*/}}
{{- define "decision-engine.secretName" -}}
{{- default (printf "%s-secrets" (include "decision-engine.fullname" .)) .Values.decisionEngine.secrets.existingSecret }}
{{- end }}

{{/*
The Secret holding the token the Groovy Runner requires on script evaluation
*/}}
{{- define "decision-engine.groovyRunnerAuthSecretName" -}}
{{- default (printf "%s-auth" (include "decision-engine.groovyRunnerName" .)) .Values.groovyRunner.auth.existingSecret }}
{{- end }}

{{/*
GROOVY_RUNNER_AUTH_TOKEN, read from the runner's auth Secret
*/}}
{{- define "decision-engine.groovyRunnerAuthTokenEnv" -}}
- name: GROOVY_RUNNER_AUTH_TOKEN
  valueFrom:
    secretKeyRef:
      name: {{ include "decision-engine.groovyRunnerAuthSecretName" . }}
      key: {{ ternary (.Values.groovyRunner.auth.existingSecretKey | default "token") "token" (not (empty .Values.groovyRunner.auth.existingSecret)) }}
{{- end }}

{{/*
Create the name for the PostgreSQL Migration Job
*/}}
{{- define "decision-engine.postgresqlMigrationName" -}}
{{- printf "%s-pg-migration" (include "decision-engine.fullname" .) }}
{{- end }}

{{/*
Create the name for the MySQL Migration Job
*/}}
{{- define "decision-engine.mysqlMigrationName" -}}
{{- printf "%s-mysql-migration" (include "decision-engine.fullname" .) }}
{{- end }}

{{/*
Create the name for the optional routing configuration Job
*/}}
{{- define "decision-engine.routingConfigName" -}}
{{- printf "%s-routing-config" (include "decision-engine.fullname" .) }}
{{- end }}

{{/*
Create the name for the analytics ClickHouse bootstrap job
*/}}
{{- define "decision-engine.analyticsClickhouseJobName" -}}
{{- printf "%s-analytics-clickhouse-init" (include "decision-engine.fullname" .) }}
{{- end }}

{{/*
Define the PostgreSQL hostname
*/}}
{{- define "decision-engine.postgresqlHost" -}}
{{- if .Values.postgresql.enabled }}
{{- if .Values.postgresql.fullnameOverride }}
{{- .Values.postgresql.fullnameOverride }}
{{- else }}
{{- printf "%s-postgresql" .Release.Name }}
{{- end }}
{{- else }}
{{- .Values.postgresql.hostname | default (printf "%s-postgresql" .Release.Name) }}
{{- end }}
{{- end }}

{{/*
Define the Redis hostname
*/}}
{{- define "decision-engine.redisHost" -}}
{{- if .Values.redis.enabled }}
{{- if .Values.redis.fullnameOverride }}
{{- printf "%s-master" .Values.redis.fullnameOverride }}
{{- else }}
{{- printf "%s-redis-master" .Release.Name }}
{{- end }}
{{- else }}
{{- .Values.redis.hostname | default (printf "%s-redis" .Release.Name) }}
{{- end }}
{{- end }}

{{/*
Define the MySQL hostname
*/}}
{{- define "decision-engine.mysqlHost" -}}
{{- if .Values.mysql.enabled }}
{{- if .Values.mysql.fullnameOverride }}
{{- .Values.mysql.fullnameOverride }}
{{- else }}
{{- printf "%s-mysql" .Release.Name }}
{{- end }}
{{- else }}
{{- .Values.mysql.hostname | default (printf "%s-mysql" .Release.Name) }}
{{- end }}
{{- end }}

{{/*
Names of the Kafka and ClickHouse this chart deploys when kafka.enabled or clickhouse.enabled
*/}}
{{- define "decision-engine.kafkaName" -}}
{{- printf "%s-kafka" (include "decision-engine.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "decision-engine.clickhouseName" -}}
{{- printf "%s-clickhouse" (include "decision-engine.fullname" .) | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Kafka brokers for the Decision Engine and for ClickHouse's Kafka engine. The chart's own Kafka
when kafka.enabled, the analytics values otherwise
*/}}
{{- define "decision-engine.kafkaBrokers" -}}
{{- if .Values.kafka.enabled }}
{{- printf "%s.%s.svc:%v" (include "decision-engine.kafkaName" .) .Release.Namespace .Values.kafka.port }}
{{- else }}
{{- .Values.analytics.kafka.brokers }}
{{- end }}
{{- end }}

{{- define "decision-engine.clickhouseKafkaBrokers" -}}
{{- if .Values.kafka.enabled }}
{{- include "decision-engine.kafkaBrokers" . }}
{{- else }}
{{- .Values.analytics.clickhouse.kafkaBrokerList }}
{{- end }}
{{- end }}

{{- define "decision-engine.clickhouseHost" -}}
{{- if .Values.clickhouse.enabled }}
{{- printf "%s.%s.svc" (include "decision-engine.clickhouseName" .) .Release.Namespace }}
{{- else }}
{{- .Values.analytics.clickhouse.host }}
{{- end }}
{{- end }}

{{/*
Pod securityContext: the chart-wide .Values.podSecurityContext with the component's keys laid over it
Usage: include "decision-engine.podSecurityContext" (dict "global" .Values.podSecurityContext "component" .Values.x.podSecurityContext)
*/}}
{{- define "decision-engine.podSecurityContext" -}}
{{- $sc := deepCopy (.global | default dict) -}}
{{- range $key, $value := (.component | default dict) }}
{{- $_ := set $sc $key $value }}
{{- end }}
{{- toYaml $sc }}
{{- end }}

{{/*
Container securityContext: the chart-wide .Values.securityContext with the
component's own keys laid over it. Keys are set one by one rather than with
merge/mergeOverwrite, because those treat an explicit `false` as empty and
would let a global `true` win over a component's `false`.
Usage: include "decision-engine.containerSecurityContext" (dict "global" .Values.securityContext "component" .Values.x.securityContext)
*/}}
{{- define "decision-engine.containerSecurityContext" -}}
{{- $sc := deepCopy (.global | default dict) -}}
{{- range $key, $value := (.component | default dict) }}
{{- $_ := set $sc $key $value }}
{{- end }}
{{- toYaml $sc }}
{{- end }}

{{/*
Environment the chart sets on the Decision Engine container, as a YAML list.
deployment.yaml drops any entry whose name extraEnvVars also sets, so a deployment that already
passes a variable through extraEnvVars keeps its own value and the container never lists a name
twice, which server-side apply rejects.
*/}}
{{- define "decision-engine.env" -}}
{{- if .Values.groovyRunner.enabled }}
- name: GROOVY_RUNNER_HOST
  value: "{{ include "decision-engine.groovyRunnerName" . }}:{{ .Values.groovyRunner.service.port }}"
{{ include "decision-engine.groovyRunnerAuthTokenEnv" . }}
{{- end }}
- name: DECISION_ENGINE__SERVER__ALLOW_PLACEHOLDER_SECRETS
  value: {{ .Values.decisionEngine.server.allowPlaceholderSecrets | toString | quote }}
- name: DECISION_ENGINE__ADMIN_SECRET__SECRET
  valueFrom:
    secretKeyRef:
      name: {{ include "decision-engine.secretName" . }}
      key: admin-secret
- name: DECISION_ENGINE__USER_AUTH__JWT_SECRET
  valueFrom:
    secretKeyRef:
      name: {{ include "decision-engine.secretName" . }}
      key: jwt-secret
- name: DECISION_ENGINE__HYPERSWITCH_SERVICE__API_KEY
  valueFrom:
    secretKeyRef:
      name: {{ include "decision-engine.secretName" . }}
      key: hyperswitch-api-key
{{- with .Values.decisionEngine.hyperswitchService.baseUrl }}
- name: DECISION_ENGINE__HYPERSWITCH_SERVICE__BASE_URL
  value: {{ . | quote }}
{{- end }}
{{- with .Values.decisionEngine.hyperswitchService.tenantId }}
- name: DECISION_ENGINE__HYPERSWITCH_SERVICE__TENANT_ID
  value: {{ . | quote }}
{{- end }}
- name: DECISION_ENGINE__SERVER__HOST
  value: {{ .Values.decisionEngine.server.host | quote }}
- name: DECISION_ENGINE__SERVER__PORT
  value: {{ .Values.decisionEngine.server.port | quote }}
- name: DECISION_ENGINE__LOG__CONSOLE__LEVEL
  value: {{ .Values.decisionEngine.logging.level | quote }}
- name: DECISION_ENGINE__LOG__CONSOLE__LOG_FORMAT
  value: {{ .Values.decisionEngine.logging.format | quote }}
- name: DECISION_ENGINE__LOG__TELEMETRY__METRICS_ENABLED
  value: {{ .Values.decisionEngine.telemetry.metricsEnabled | quote }}
- name: DECISION_ENGINE__LOG__TELEMETRY__IGNORE_ERRORS
  value: {{ .Values.decisionEngine.telemetry.ignoreErrors | quote }}
- name: DECISION_ENGINE__LOG__TELEMETRY__OTEL_EXPORTER_OTLP_ENDPOINT
  value: {{ .Values.decisionEngine.telemetry.otelExporterOtlpEndpoint | quote }}
- name: DECISION_ENGINE__LOG__TELEMETRY__OTEL_EXPORTER_OTLP_TIMEOUT
  value: {{ .Values.decisionEngine.telemetry.otelExporterOtlpTimeout | quote }}
- name: DECISION_ENGINE__LIMIT__REQUEST_COUNT
  value: {{ .Values.decisionEngine.rateLimit.requestCount | quote }}
- name: DECISION_ENGINE__LIMIT__DURATION
  value: {{ .Values.decisionEngine.rateLimit.duration | quote }}
- name: DECISION_ENGINE__CACHE__TTI
  value: {{ .Values.decisionEngine.cache.tti | quote }}
- name: DECISION_ENGINE__CACHE__MAX_CAPACITY
  value: {{ .Values.decisionEngine.cache.maxCapacity | quote }}
{{- if .Values.decisionEngine.usePostgreSQL }}
- name: DECISION_ENGINE__PG_DATABASE__PG_HOST
  value: {{ include "decision-engine.postgresqlHost" . | quote }}
- name: DECISION_ENGINE__PG_DATABASE__PG_PORT
  value: {{ .Values.postgresql.port | quote }}
- name: DECISION_ENGINE__PG_DATABASE__PG_USERNAME
  value: {{ .Values.postgresql.auth.username | quote }}
- name: DECISION_ENGINE__PG_DATABASE__PG_PASSWORD
  value: {{ .Values.postgresql.auth.password | quote }}
- name: DECISION_ENGINE__PG_DATABASE__PG_DBNAME
  value: {{ .Values.postgresql.auth.database | quote }}
{{- end }}
{{- if .Values.decisionEngine.useMySQL }}
- name: DECISION_ENGINE__DATABASE__HOST
  value: {{ include "decision-engine.mysqlHost" . | quote }}
- name: DECISION_ENGINE__DATABASE__PORT
  value: {{ .Values.mysql.port | quote }}
- name: DECISION_ENGINE__DATABASE__USERNAME
  value: {{ .Values.mysql.auth.username | default "root" | quote }}
- name: DECISION_ENGINE__DATABASE__PASSWORD
  value: {{ .Values.mysql.auth.rootPassword | default "root" | quote }}
- name: DECISION_ENGINE__DATABASE__DBNAME
  value: {{ .Values.mysql.auth.database | default "jdb" | quote }}
{{- end }}
{{- if .Values.decisionEngine.useRedis }}
- name: DECISION_ENGINE__REDIS__HOST
  value: {{ include "decision-engine.redisHost" . | quote }}
- name: DECISION_ENGINE__REDIS__PORT
  value: {{ .Values.redis.port | quote }}
{{- end }}
{{- if ne .Values.decisionEngine.secrets.secretsManager "no_encryption" }}
- name: DECISION_ENGINE__SECRETS_MANAGEMENT__SECRETS_MANAGER
  value: {{ .Values.decisionEngine.secrets.secretsManager | quote }}
- name: DECISION_ENGINE__SECRETS_MANAGEMENT__AWS_KMS__KEY_ID
  value: {{ .Values.decisionEngine.secrets.awsKms.keyId | quote }}
- name: DECISION_ENGINE__SECRETS_MANAGEMENT__AWS_KMS__REGION
  value: {{ .Values.decisionEngine.secrets.awsKms.region | quote }}
{{- end }}
- name: DECISION_ENGINE__API_CLIENT__CLIENT_IDLE_TIMEOUT
  value: {{ .Values.decisionEngine.apiClient.clientIdleTimeout | quote }}
- name: DECISION_ENGINE__API_CLIENT__POOL_MAX_IDLE_PER_HOST
  value: {{ .Values.decisionEngine.apiClient.poolMaxIdlePerHost | quote }}
{{- with .Values.decisionEngine.apiClient.identity }}
- name: DECISION_ENGINE__API_CLIENT__IDENTITY
  value: {{ . | quote }}
{{- end }}
# analytics.kafka.enabled / analytics.clickhouse.enabled are the real switches; there is
# no top-level `analytics.enabled` field in the config schema.
- name: DECISION_ENGINE__ANALYTICS__KAFKA__ENABLED
  value: {{ ternary "true" "false" .Values.analytics.enabled | quote }}
- name: DECISION_ENGINE__ANALYTICS__KAFKA__BROKERS
  value: {{ include "decision-engine.kafkaBrokers" . | quote }}
- name: DECISION_ENGINE__ANALYTICS__KAFKA__API_TOPIC
  value: {{ .Values.analytics.kafka.apiTopic | quote }}
- name: DECISION_ENGINE__ANALYTICS__KAFKA__DOMAIN_TOPIC
  value: {{ .Values.analytics.kafka.domainTopic | quote }}
- name: DECISION_ENGINE__ANALYTICS__CLICKHOUSE__ENABLED
  value: {{ ternary "true" "false" .Values.analytics.enabled | quote }}
- name: DECISION_ENGINE__ANALYTICS__CLICKHOUSE__URL
  value: {{ printf "http://%s:%v" (include "decision-engine.clickhouseHost" .) .Values.analytics.clickhouse.httpPort | quote }}
- name: DECISION_ENGINE__ANALYTICS__CLICKHOUSE__DATABASE
  value: {{ .Values.analytics.clickhouse.database | quote }}
- name: DECISION_ENGINE__ANALYTICS__CLICKHOUSE__USER
  value: {{ .Values.analytics.clickhouse.user | quote }}
- name: DECISION_ENGINE__ANALYTICS__CLICKHOUSE__PASSWORD
  value: {{ .Values.analytics.clickhouse.password | quote }}
{{- end }}
