# Database module interface.
# Provider-specific implementations are in providers/aws/database/ (AWS RDS)
# and via Hetzner Managed PostgreSQL in environments/production/main.tf.
#
# PostgreSQL requirements:
# - PostgreSQL 15+
# - Automated daily backups with PITR
# - Read replica support (for analytics, future)
# - Must reside in the same datacenter/region as API servers to avoid egress
# - Session-mode connection pooler ONLY (never transaction-mode)
#   See migration 011 for the critical note on Supabase/Supavisor port requirements.
#
# On Hetzner: use Hetzner Managed PostgreSQL (provisioned inline in environments/production/main.tf).
# On AWS: use the aws/database/ provider module (RDS PostgreSQL).
