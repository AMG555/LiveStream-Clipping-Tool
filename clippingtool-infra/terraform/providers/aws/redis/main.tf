terraform {
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

# AWS ElastiCache Redis — managed Redis for job queue and cache

variable "cluster_id" {
  default = "clippingtool"
}

variable "node_type" {
  default = "cache.t3.small"  # Upgrade to cache.m7g.large for high-throughput production
}

variable "vpc_id" {
  type = string
}

variable "subnet_ids" {
  type = list(string)
}

variable "allowed_cidr_blocks" {
  description = "CIDR blocks allowed to connect to Redis (API + worker server IPs)"
  type        = list(string)
}

resource "aws_elasticache_subnet_group" "main" {
  name       = "clippingtool"
  subnet_ids = var.subnet_ids
}

resource "aws_security_group" "redis" {
  name   = "clippingtool-redis"
  vpc_id = var.vpc_id

  ingress {
    from_port   = 6380
    to_port     = 6380
    protocol    = "tcp"
    cidr_blocks = var.allowed_cidr_blocks
  }
}

resource "aws_elasticache_replication_group" "main" {
  replication_group_id = var.cluster_id
  description          = "ClippingTool job queue and cache"
  node_type            = var.node_type
  num_cache_clusters   = 2    # Primary + replica for HA
  port                 = 6380
  parameter_group_name = "default.redis7"
  engine_version       = "7.0"
  subnet_group_name    = aws_elasticache_subnet_group.main.name
  security_group_ids   = [aws_security_group.redis.id]
  at_rest_encryption_enabled  = true
  transit_encryption_enabled  = true
  automatic_failover_enabled  = true
  multi_az_enabled             = true
  snapshot_retention_limit     = 7

  tags = {
    Name       = "clippingtool-redis"
    managed_by = "terraform"
  }
}

output "primary_endpoint" {
  value = aws_elasticache_replication_group.main.primary_endpoint_address
}
