variable "region" {
  description = "Geographic region identifier (e.g. eu-west, us-east)"
  type        = string
}

variable "server_count" {
  description = "Number of media node servers to provision"
  type        = number
  default     = 1
}

variable "capacity_limit" {
  description = "Maximum streams this node should be scheduled (control plane setting)"
  type        = number
  default     = 20
}

variable "ssh_key_name" {
  description = "Name of the SSH key registered with the cloud provider"
  type        = string
}

variable "private_network_id" {
  description = "ID of the private network for internal service communication"
  type        = string
  default     = null
}
