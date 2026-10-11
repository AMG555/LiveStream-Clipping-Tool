variable "region"       { type = string; description = "Hetzner datacenter region" }
variable "server_count" { type = number; description = "Number of FFmpeg worker servers"; default = 2 }
variable "ssh_key_name" { type = string; description = "SSH key registered in Hetzner Cloud" }
