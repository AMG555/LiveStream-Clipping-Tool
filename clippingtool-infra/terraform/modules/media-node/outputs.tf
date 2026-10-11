output "server_ips" {
  description = "Public IP addresses of the provisioned media node servers"
  value       = []  # Implemented by provider-specific modules
}

output "server_ids" {
  description = "Cloud provider IDs of the servers"
  value       = []
}
