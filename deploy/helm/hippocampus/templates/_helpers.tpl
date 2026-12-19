{{- define "hippocampus.fullname" -}}
{{- printf "%s-hippocampus" .Release.Name | trunc 63 | trimSuffix "-" }}
{{- end }}

{{- define "hippocampus.adminSecret" -}}
{{- default (printf "%s-admin" (include "hippocampus.fullname" .)) .Values.admin.existingSecret }}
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
