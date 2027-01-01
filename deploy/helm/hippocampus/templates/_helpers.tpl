{{- define "hippocampus.fullname" -}}
{{- printf "%s-hippocampus" .Release.Name | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "hippocampus.adminSecret" -}}
{{- default (printf "%s-admin" (include "hippocampus.fullname" .)) .Values.admin.existingSecret }}
{{- end }}

{{- define "hippocampus.validateTls" -}}
{{- if and (hasKey (.Values.tls | default dict) "enabled") (not (kindIs "bool" (.Values.tls).enabled)) }}
{{- fail (printf "tls.enabled must be true or false, not %q" (toString .Values.tls.enabled)) }}
{{- end }}
{{- if (.Values.tls).enabled }}
{{- if not (or .Values.tls.hosts .Values.tls.existingSecret) }}
{{- fail "tls.enabled needs tls.hosts or tls.existingSecret" }}
{{- end }}
{{- if and .Values.tls.hosts .Values.tls.existingSecret }}
{{- fail "set tls.hosts or tls.existingSecret, not both" }}
{{- end }}
{{- if and .Values.tls.authorityKey (not .Values.tls.existingSecret) }}
{{- fail "tls.authorityKey needs tls.existingSecret" }}
{{- end }}
{{- end }}
{{- end }}

{{- define "hippocampus.labels" -}}
app.kubernetes.io/name: hippocampus
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version }}
{{- end }}

{{- define "hippocampus.selectorLabels" -}}
app.kubernetes.io/name: hippocampus
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}
