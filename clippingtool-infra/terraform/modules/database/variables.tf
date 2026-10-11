variable "region"          { type = string; description = "Cloud region / datacenter" }
variable "server_type"     { type = string; description = "DB instance size (e.g. cx21, db.t3.medium)"; default = "cx21" }
variable "postgres_version" { type = string; description = "PostgreSQL major version"; default = "15" }
