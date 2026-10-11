terraform {
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 5.0"
    }
  }
}

# AWS RDS PostgreSQL — managed database for the control plane

variable "db_identifier" {
  default = "clippingtool-production"
}

variable "db_name" {
  default = "clippingtool"
}

variable "db_username" {
  default = "clippingtool"
}

variable "db_password" {
  type      = string
  sensitive = true
}

variable "instance_class" {
  default = "db.t3.medium"  # Upgrade to db.m6g.large for production
}

variable "vpc_id" {
  type = string
}

variable "subnet_ids" {
  type = list(string)
}

variable "allowed_cidr_blocks" {
  description = "CIDR blocks allowed to connect to PostgreSQL (API server IPs)"
  type        = list(string)
}

resource "aws_db_subnet_group" "main" {
  name       = "clippingtool"
  subnet_ids = var.subnet_ids
}

resource "aws_security_group" "rds" {
  name   = "clippingtool-rds"
  vpc_id = var.vpc_id

  ingress {
    from_port   = 5432
    to_port     = 5432
    protocol    = "tcp"
    cidr_blocks = var.allowed_cidr_blocks
  }
}

resource "aws_db_instance" "main" {
  identifier              = var.db_identifier
  engine                  = "postgres"
  engine_version          = "15"
  instance_class          = var.instance_class
  allocated_storage       = 100
  max_allocated_storage   = 1000  # Enable auto-scaling storage
  db_name                 = var.db_name
  username                = var.db_username
  password                = var.db_password
  db_subnet_group_name    = aws_db_subnet_group.main.name
  vpc_security_group_ids  = [aws_security_group.rds.id]
  multi_az                = true   # Enable for production HA
  backup_retention_period = 7      # 7-day PITR window
  deletion_protection     = true
  storage_encrypted       = true
  skip_final_snapshot     = false
  final_snapshot_identifier = "${var.db_identifier}-final-snapshot"

  tags = {
    Name       = "clippingtool-postgres"
    managed_by = "terraform"
  }
}

output "endpoint" {
  value = aws_db_instance.main.endpoint
}
