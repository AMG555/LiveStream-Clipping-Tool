#!/bin/sh
# Quick verification of suites 5-7 for CI environments
REPO="$(cd "$(dirname "$0")/../../.." && pwd)"
P=0; F=0

chk_file() {
  if [ -f "$1" ]; then
    echo "PASS: $2"; P=$((P+1))
  else
    echo "FAIL: $2"; F=$((F+1))
  fi
}

chk_grep() {
  COUNT=$(grep -r "$1" "$REPO/$2" 2>/dev/null | wc -l)
  if [ "$COUNT" -gt 0 ]; then
    echo "PASS: $3"; P=$((P+1))
  else
    echo "FAIL: $3 (grep: '$1' in $2)"; F=$((F+1))
  fi
}

chk_grep_zero() {
  COUNT=$(grep -r "$1" "$REPO/$2" 2>/dev/null | wc -l)
  if [ "$COUNT" -eq 0 ]; then
    echo "PASS: $3"; P=$((P+1))
  else
    echo "FAIL: $3 (found $COUNT occurrences)"; F=$((F+1))
  fi
}

echo "=== Suite 5: Architecture Invariants ==="
chk_grep "rename" "clippingtool-media-node/agent/src/segment_reporter.rs" "atomic rename in segment_reporter"
chk_grep_zero "OpenOptions.*append\|append(true)" "clippingtool-media-node/agent/src/segment_reporter.rs" "no append-only writes in segment_reporter"
chk_grep "degraded" "clippingtool-api/src/media_orchestrator/reconciliation/reconciler.rs" "degraded detection in reconciler"
chk_grep "CAPACITY_SAFETY_MARGIN" "clippingtool-api/src/media_orchestrator" "5D scheduler capacity margin"
chk_grep "SIGTERM" "clippingtool-media-node/agent/src" "graceful SIGTERM shutdown in media agent"
# Use -E for extended regex in POSIX sh
chk_grep_ext() {
  COUNT=$(grep -rE "$1" "$REPO/$2" 2>/dev/null | wc -l)
  if [ "$COUNT" -gt 0 ]; then
    echo "PASS: $3"; P=$((P+1))
  else
    echo "FAIL: $3 (grep -E: '$1' in $2)"; F=$((F+1))
  fi
}
chk_grep_ext "hmac|sha2" "clippingtool-api/Cargo.toml" "HMAC/sha2 crates in Cargo.toml"
chk_grep "pool_type\|PoolType" "clippingtool-api/src/workers" "worker pool types"

echo ""
echo "=== Suite 6: Observability & Alerting ==="
chk_file "$REPO/clippingtool-infra/observability/alerts.yml" "alerts.yml exists"
chk_file "$REPO/clippingtool-infra/observability/alertmanager.yml" "alertmanager.yml exists"
chk_grep "MediaNodeHeartbeatStale" "clippingtool-infra/observability/alerts.yml" "MediaNodeHeartbeatStale alert"
chk_grep "AllMediaNodesOffline" "clippingtool-infra/observability/alerts.yml" "AllMediaNodesOffline alert"
chk_grep "StreamsDegradedHigh" "clippingtool-infra/observability/alerts.yml" "StreamsDegradedHigh alert"
chk_grep "RecordingSegmentGap" "clippingtool-infra/observability/alerts.yml" "RecordingSegmentGap alert"
chk_grep "APIHighErrorRate" "clippingtool-infra/observability/alerts.yml" "APIHighErrorRate alert"
chk_grep "RedisDown" "clippingtool-infra/observability/alerts.yml" "RedisDown alert"
chk_grep "ClipQueueBacklogHigh" "clippingtool-infra/observability/alerts.yml" "ClipQueueBacklogHigh alert"
chk_grep "StreamFailedState" "clippingtool-infra/observability/alerts.yml" "StreamFailedState alert"
chk_grep "pagerduty_configs" "clippingtool-infra/observability/alertmanager.yml" "PagerDuty in alertmanager"
chk_grep "slack_configs" "clippingtool-infra/observability/alertmanager.yml" "Slack in alertmanager"
chk_grep "inhibit_rules" "clippingtool-infra/observability/alertmanager.yml" "inhibit_rules in alertmanager"
chk_grep "rule_files" "clippingtool-infra/observability/prometheus.yml" "rule_files in prometheus.yml"

echo ""
echo "=== Suite 7: Runbook & Infrastructure ==="
chk_file "$REPO/clippingtool-infra/RUNBOOK.md" "RUNBOOK.md exists"
chk_grep "Database Failover" "clippingtool-infra/RUNBOOK.md" "DB failover procedure"
chk_grep "Database Backup" "clippingtool-infra/RUNBOOK.md" "DB backup procedure"
chk_grep "Deployment Rollback" "clippingtool-infra/RUNBOOK.md" "deployment rollback procedure"
chk_grep "Post-Incident" "clippingtool-infra/RUNBOOK.md" "post-incident procedure"
chk_grep "Recording Gap" "clippingtool-infra/RUNBOOK.md" "recording gap procedure"
chk_grep "Media Node Offline" "clippingtool-infra/RUNBOOK.md" "media node offline procedure"

echo ""
echo "==========================="
echo "  PASS: $P   FAIL: $F"
if [ "$F" -eq 0 ]; then
  echo "  ALL PASSED"; exit 0
else
  echo "  SOME FAILED"; exit 1
fi
