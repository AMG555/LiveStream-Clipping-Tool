variable "region"       { type = string; description = "Cloud region / datacenter" }
variable "server_type"  { type = string; description = "Redis instance size"; default = "cx11" }
variable "redis_version" { type = string; description = "Redis major version"; default = "7" }
