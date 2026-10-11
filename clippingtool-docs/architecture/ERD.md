# ClippingTool — Entity-Relationship Diagram

All tables include `created_at TIMESTAMPTZ DEFAULT now()` and `updated_at TIMESTAMPTZ DEFAULT now()`
unless marked otherwise. UUIDs are used for all primary keys.

---

## Identity & Access

### `organizations`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `name` | TEXT NOT NULL | Display name |
| `slug` | TEXT UNIQUE NOT NULL | URL-safe identifier |
| `plan` | TEXT NOT NULL | `free` \| `pro` \| `enterprise` |
| `settings` | JSONB | Org-level feature flags |
| `created_at` | TIMESTAMPTZ | |
| `updated_at` | TIMESTAMPTZ | |

### `users`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `email` | TEXT UNIQUE NOT NULL | |
| `password_hash` | TEXT NOT NULL | Argon2 |
| `display_name` | TEXT | |
| `avatar_url` | TEXT | |
| `email_verified` | BOOLEAN DEFAULT false | |
| `mfa_enabled` | BOOLEAN DEFAULT false | |
| `mfa_secret` | TEXT | Encrypted at rest |
| `last_login_at` | TIMESTAMPTZ | |
| `created_at` | TIMESTAMPTZ | |
| `updated_at` | TIMESTAMPTZ | |

### `memberships`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | |
| `user_id` | UUID FK → users | |
| `role_id` | UUID FK → roles | |
| `invited_by` | UUID FK → users | |
| `accepted_at` | TIMESTAMPTZ | NULL = pending |
| `created_at` | TIMESTAMPTZ | |

Unique constraint: `(organization_id, user_id)`

### `roles`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | NULL = system role |
| `name` | TEXT NOT NULL | `owner` \| `administrator` \| `editor` \| `publisher` |
| `is_system` | BOOLEAN DEFAULT false | System roles cannot be deleted |
| `created_at` | TIMESTAMPTZ | |

### `permissions`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `role_id` | UUID FK → roles | |
| `resource` | TEXT NOT NULL | e.g. `stream`, `clip`, `asset` |
| `action` | TEXT NOT NULL | e.g. `read`, `create`, `delete` |

---

## Live Media

### `streams`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `name` | TEXT NOT NULL | |
| `description` | TEXT | |
| `media_node_id` | UUID FK → media_nodes | Assigned node |
| `status` | TEXT NOT NULL | `inactive` \| `live` \| `error` |
| `is_24_7` | BOOLEAN DEFAULT false | |
| `created_by` | UUID FK → users | |
| `created_at` | TIMESTAMPTZ | |
| `updated_at` | TIMESTAMPTZ | |

RLS policy: `organization_id = current_setting('app.organization_id')::UUID`

### `stream_credentials`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `stream_id` | UUID FK → streams | |
| `organization_id` | UUID FK → organizations | RLS key |
| `stream_key` | TEXT UNIQUE NOT NULL | RTMP stream key (hashed in logs) |
| `created_at` | TIMESTAMPTZ | |
| `rotated_at` | TIMESTAMPTZ | |

### `media_nodes`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `hostname` | TEXT NOT NULL | |
| `region` | TEXT NOT NULL | e.g. `eu-west`, `us-east` |
| `state` | TEXT NOT NULL | `provisioning` \| `active` \| `draining` \| `maintenance` \| `offline` |
| `capacity_limit` | INTEGER NOT NULL | Max streams (scheduler target) |
| `active_streams` | INTEGER DEFAULT 0 | |
| `aggregate_bitrate_kbps` | BIGINT DEFAULT 0 | |
| `disk_usage_pct` | REAL DEFAULT 0 | |
| `cpu_pct` | REAL DEFAULT 0 | |
| `memory_pct` | REAL DEFAULT 0 | |
| `last_heartbeat_at` | TIMESTAMPTZ | |
| `created_at` | TIMESTAMPTZ | |

### `recordings`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `stream_id` | UUID FK → streams | |
| `media_node_id` | UUID FK → media_nodes | |
| `started_at` | TIMESTAMPTZ | |
| `ended_at` | TIMESTAMPTZ | NULL = still recording |
| `status` | TEXT NOT NULL | `recording` \| `complete` \| `error` |
| `created_at` | TIMESTAMPTZ | |

### `recording_segments`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `recording_id` | UUID FK → recordings | |
| `stream_id` | UUID FK → streams | |
| `media_node_id` | UUID FK → media_nodes | |
| `segment_index` | INTEGER NOT NULL | Sequence number |
| `start_time` | TIMESTAMPTZ NOT NULL | Wall-clock start |
| `end_time` | TIMESTAMPTZ NOT NULL | Wall-clock end |
| `duration_secs` | REAL NOT NULL | |
| `storage_path` | TEXT NOT NULL | Absolute path on NVMe or R2 key |
| `storage_location` | TEXT NOT NULL | `local` \| `r2` |
| `size_bytes` | BIGINT NOT NULL | |
| `status` | TEXT NOT NULL | `local` \| `archived` \| `deleted` |
| `created_at` | TIMESTAMPTZ | |

Index: `(stream_id, start_time, end_time)` — used for clip range queries

---

## Content

### `assets`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `name` | TEXT NOT NULL | |
| `type` | TEXT NOT NULL | `recording` \| `upload` \| `clip_export` |
| `r2_key` | TEXT | R2 object key |
| `size_bytes` | BIGINT | |
| `duration_secs` | REAL | |
| `mime_type` | TEXT | |
| `metadata` | JSONB | Resolution, codec, bitrate etc. |
| `created_by` | UUID FK → users | |
| `created_at` | TIMESTAMPTZ | |
| `updated_at` | TIMESTAMPTZ | |

### `clips`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `title` | TEXT NOT NULL | |
| `source_recording_id` | UUID FK → recordings | |
| `source_start_time` | TIMESTAMPTZ NOT NULL | |
| `source_end_time` | TIMESTAMPTZ NOT NULL | |
| `current_version` | INTEGER DEFAULT 1 | Optimistic lock pointer |
| `status` | TEXT NOT NULL | `draft` \| `processing` \| `ready` \| `error` |
| `created_by` | UUID FK → users | |
| `created_at` | TIMESTAMPTZ | |
| `updated_at` | TIMESTAMPTZ | |

### `clip_versions`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `clip_id` | UUID FK → clips | |
| `organization_id` | UUID FK → organizations | RLS key |
| `version` | INTEGER NOT NULL | Increments on each save |
| `operations` | JSONB NOT NULL | Array of edit operations applied |
| `output_r2_key` | TEXT | NULL until processing complete |
| `processing_job_id` | UUID FK → processing_jobs | |
| `status` | TEXT NOT NULL | `pending` \| `processing` \| `ready` \| `error` |
| `created_by` | UUID FK → users | |
| `created_at` | TIMESTAMPTZ | |

Unique constraint: `(clip_id, version)`

### `branding_presets`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `name` | TEXT NOT NULL | |
| `config` | JSONB NOT NULL | Logo position, watermark, colors, fonts |
| `is_default` | BOOLEAN DEFAULT false | |
| `created_by` | UUID FK → users | |
| `created_at` | TIMESTAMPTZ | |

---

## Distribution

### `destinations`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `name` | TEXT NOT NULL | |
| `type` | TEXT NOT NULL | `youtube` \| `facebook` \| `rtmp_custom` |
| `status` | TEXT NOT NULL | `active` \| `error` \| `disconnected` |
| `created_by` | UUID FK → users | |
| `created_at` | TIMESTAMPTZ | |
| `updated_at` | TIMESTAMPTZ | |

### `destination_credentials`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `destination_id` | UUID FK → destinations | |
| `organization_id` | UUID FK → organizations | RLS key |
| `rtmp_url` | TEXT | Encrypted at rest |
| `stream_key` | TEXT | Encrypted at rest |
| `oauth_access_token` | TEXT | Encrypted at rest |
| `oauth_refresh_token` | TEXT | Encrypted at rest |
| `token_expires_at` | TIMESTAMPTZ | |
| `created_at` | TIMESTAMPTZ | |
| `updated_at` | TIMESTAMPTZ | |

### `publishing_jobs`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `stream_id` | UUID FK → streams | NULL for VOD publishing |
| `clip_version_id` | UUID FK → clip_versions | NULL for live publishing |
| `destination_id` | UUID FK → destinations | |
| `type` | TEXT NOT NULL | `live` \| `vod` |
| `status` | TEXT NOT NULL | `scheduled` \| `active` \| `complete` \| `error` |
| `scheduled_at` | TIMESTAMPTZ | |
| `started_at` | TIMESTAMPTZ | |
| `ended_at` | TIMESTAMPTZ | |
| `error_message` | TEXT | |
| `created_by` | UUID FK → users | |
| `created_at` | TIMESTAMPTZ | |

---

## Operations

### `processing_jobs`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `type` | TEXT NOT NULL | `clip_copy` \| `clip_transcode` \| `thumbnail` \| `media_processing` \| `publishing` |
| `queue` | TEXT NOT NULL | Redis queue name |
| `payload` | JSONB NOT NULL | Job parameters (mirrors clippingtool-types structs) |
| `status` | TEXT NOT NULL | `queued` \| `running` \| `complete` \| `failed` \| `dead` |
| `worker_id` | TEXT | Which FFmpeg worker picked this up |
| `attempts` | INTEGER DEFAULT 0 | |
| `max_attempts` | INTEGER DEFAULT 3 | |
| `error_message` | TEXT | |
| `queued_at` | TIMESTAMPTZ DEFAULT now() | |
| `started_at` | TIMESTAMPTZ | |
| `completed_at` | TIMESTAMPTZ | |
| `created_at` | TIMESTAMPTZ | |

### `notifications`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | RLS key |
| `user_id` | UUID FK → users | Target user |
| `type` | TEXT NOT NULL | e.g. `job_complete`, `stream_offline`, `invite` |
| `payload` | JSONB NOT NULL | Event-specific data |
| `read_at` | TIMESTAMPTZ | NULL = unread |
| `created_at` | TIMESTAMPTZ | |

### `audit_logs`
| Column | Type | Notes |
|---|---|---|
| `id` | UUID PK | |
| `organization_id` | UUID FK → organizations | |
| `actor_user_id` | UUID FK → users | |
| `action` | TEXT NOT NULL | e.g. `clip.created`, `stream.deleted` |
| `resource_type` | TEXT NOT NULL | |
| `resource_id` | UUID | |
| `old_value` | JSONB | Before state (for updates) |
| `new_value` | JSONB | After state |
| `ip_address` | INET | |
| `user_agent` | TEXT | |
| `created_at` | TIMESTAMPTZ | Append-only — no updates |

Audit logs are append-only. No `updated_at`. No DELETE permission on this table.

---

## Key indexes (beyond PKs and FKs)

```sql
-- Segment lookup for clip range queries
CREATE INDEX idx_recording_segments_stream_time
  ON recording_segments(stream_id, start_time, end_time);

-- Job queue polling
CREATE INDEX idx_processing_jobs_queue_status
  ON processing_jobs(queue, status) WHERE status = 'queued';

-- Notification polling
CREATE INDEX idx_notifications_user_unread
  ON notifications(user_id, created_at) WHERE read_at IS NULL;

-- Audit log org-scoped queries
CREATE INDEX idx_audit_logs_org_created
  ON audit_logs(organization_id, created_at DESC);
```
