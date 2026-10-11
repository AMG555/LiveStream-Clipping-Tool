# Redis module interface.
# Provider-specific implementations are in providers/aws/redis/ (AWS ElastiCache)
# and via Hetzner Managed Redis in environments/production/main.tf.
#
# Redis requirements:
# - Redis 7+
# - TLS transport required (Upstash requires rediss:// for BLPOP; Hetzner/AWS also TLS)
# - Persistence: AOF or RDB — worker BLPOP queues must survive a Redis restart
# - Must reside in the same datacenter/region as API servers and workers
# - BLPOP compatibility required (transaction-mode proxies break blocking commands)
#
# On Hetzner: use Hetzner Managed Redis (provisioned inline in environments/production/main.tf).
# On AWS: use the aws/redis/ provider module (ElastiCache Redis).
