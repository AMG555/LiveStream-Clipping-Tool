/**
 * Zod runtime schemas for all API response shapes.
 *
 * PURPOSE
 * -------
 * Every value that crosses the network boundary is untrusted. TypeScript `as T`
 * casts give compile-time safety but nothing at runtime — if the API returns an
 * unexpected shape (schema drift, partial migration, bad deploy), the cast
 * silently succeeds and the bad data propagates into state.
 *
 * These schemas are the single source of truth for what the API actually returns.
 * When a schema parse fails, `apiRequest()` throws a typed `ApiError` with
 * code `SCHEMA_MISMATCH` rather than letting corrupted data into the app.
 *
 * MAINTENANCE
 * -----------
 * Keep these schemas in sync with the Rust types in `clippingtool-types`.
 * The compile-time contract crate (`clippingtool-types`) is the backend source
 * of truth; these schemas are the frontend mirror.
 *
 * When adding a new API field:
 *   1. Add it to the Rust struct in `clippingtool-types`
 *   2. Add it here with `.optional()` if it might be absent on older records
 *   3. Add it to the TypeScript interface in the relevant `*.ts` API module
 */

import { z } from "zod";

// ── Primitives ────────────────────────────────────────────────────────────────

const uuid = z.string().uuid();
const isoDate = z.string().datetime({ offset: true });
const nullableString = z.string().nullable();
const nullableDate = isoDate.nullable();

// ── Streams ───────────────────────────────────────────────────────────────────

export const StreamActualStateSchema = z.enum([
  "provisioning",
  "ready",
  "starting",
  "live",
  "degraded",
  "recovering",
  "stopping",
  "stopped",
  "failed",
]);

export const StreamDesiredStateSchema = z.enum(["live", "stopped"]);

export const StreamSchema = z.object({
  id: uuid,
  name: z.string(),
  status: StreamActualStateSchema,
  desired_state: StreamDesiredStateSchema,
  stream_key_hint: z.string(),
  ingest_url: nullableString,
  srt_ingest_url: nullableString,
  playback_url: nullableString,
  active_media_node_id: nullableString,
  last_error: nullableString,
  live_started_at: z.string().datetime({ offset: true }).nullable().optional(),
  created_at: isoDate,
  updated_at: isoDate,
});

export const CreatedStreamSchema = StreamSchema.omit({
  stream_key_hint: true,
}).extend({
  stream_key: z.string(),
  node_id: z.string(),
  node_name: z.string(),
});

export const PaginatedStreamsSchema = z.object({
  data: z.array(StreamSchema),
  limit: z.number().int().nonnegative(),
  has_more: z.boolean().optional(),
  next_cursor: z.string().datetime({ offset: true }).nullable().optional(),
  // Legacy: offset-based pagination (kept for schema compat during migration)
  offset: z.number().int().nonnegative().optional(),
});

export const RotateKeyResponseSchema = z.object({
  stream_key: z.string(),
  ingest_url: z.string(),
  srt_ingest_url: nullableString,
  message: z.string(),
});

export const OrgQuotaSchema = z.object({
  organization_id: uuid,
  max_concurrent_streams: z.number().int().nonnegative(),
  current_streams: z.number().int().nonnegative(),
});

// ── Clips ─────────────────────────────────────────────────────────────────────

export const ClipStatusSchema = z.enum([
  "queued",
  "processing",
  "ready",
  "failed",
  "deleted",
]);

export const ClipSchema = z.object({
  id: uuid,
  organization_id: uuid,
  title: z.string(),
  status: ClipStatusSchema,
  source_asset_id: uuid.nullable(),
  source_stream_id: uuid.nullable(),
  start_time: nullableDate,
  end_time: nullableDate,
  start_offset_ms: z.number().int().nullable(),
  end_offset_ms: z.number().int().nullable(),
  output_key: nullableString,
  version: z.number().int(),
  created_at: isoDate,
  updated_at: isoDate,
});

export const PaginatedClipsSchema = z.object({
  data: z.array(ClipSchema),
  limit: z.number().int().nonnegative(),
  offset: z.number().int().nonnegative().optional().default(0),
  has_more: z.boolean().optional(),
  next_cursor: z.string().nullable().optional(),
});

export const CreateClipResponseSchema = z.object({
  id: uuid,
  title: z.string(),
  status: ClipStatusSchema,
  version: z.number().int(),
  created_at: isoDate,
  start_time: nullableDate,
  end_time: nullableDate,
  duration_secs: z.number(),
  has_archived_segments: z.boolean(),
  message: z.string(),
});

export const ClipDownloadSchema = z.object({
  url: z.string().url(),
  output_key: z.string(),
  expires_in: z.number().int().positive(),
});

export const ClipThumbnailSchema = z.object({
  url: z.string().url(),
  thumb_key: z.string(),
  expires_in: z.number().int().positive(),
});

export const ClipMarkerSchema = z.object({
  marker_id: z.string(),
  stream_id: uuid,
  marked_at: isoDate,
  stopped_at: nullableDate,
  status: z.enum(["open", "stopped"]),
  label: nullableString,
  clip_id: uuid.nullable(),
});

export const ProcessingJobSchema = z.object({
  id: z.string(),
  job_type: z.string(),
  status: z.enum(["pending", "running", "completed", "failed", "dead"]),
  queue_name: z.string(),
  worker_pool_type: z.string(),
  priority: z.enum(["high", "normal", "low"]),
  enqueued_at: isoDate,
  started_at: nullableDate,
  completed_at: nullableDate,
  error_message: nullableString,
});

// ── Destinations ──────────────────────────────────────────────────────────────

export const DestinationPlatformSchema = z.enum([
  "youtube",
  "facebook",
  "twitch",
  "rtmp_custom",
]);

export const DestinationStatusSchema = z.enum(["active", "inactive", "error"]);

export const DestinationSchema = z.object({
  id: uuid,
  name: z.string(),
  platform: DestinationPlatformSchema,
  status: DestinationStatusSchema,
  created_at: isoDate,
  updated_at: isoDate,
});

export const PaginatedDestinationsSchema = z.object({
  data: z.array(DestinationSchema),
  limit: z.number().int().nonnegative(),
  offset: z.number().int().nonnegative(),
});

// ── Publishing ────────────────────────────────────────────────────────────────

export const PublishingJobStatusSchema = z.enum([
  "queued",
  "pending",
  "running",
  "completed",
  "failed",
  "cancelled",
]);

export const PlatformSchema = z.enum(["youtube", "facebook", "rtmp", "custom"]);

export const PublishingJobSchema = z.object({
  id: uuid,
  organization_id: uuid,
  clip_id: uuid,
  destination_id: uuid,
  clip_title: z.string().optional(),
  destination_name: z.string().optional(),
  platform: PlatformSchema.optional(),
  status: PublishingJobStatusSchema,
  scheduled_at: nullableDate,
  started_at: nullableDate,
  completed_at: nullableDate,
  error_message: nullableString,
  created_at: isoDate,
});

export const ListPublishingJobsResponseSchema = z.object({
  data: z.array(PublishingJobSchema),
  limit: z.number().int().nonnegative(),
  offset: z.number().int().nonnegative(),
});

// ── Assets ────────────────────────────────────────────────────────────────────

export const AssetSchema = z.object({
  id: uuid,
  organization_id: uuid,
  name: z.string(),
  type: z.enum(["recording", "upload", "clip_export"]),
  size_bytes: z.number().int().nonnegative(),
  duration_secs: z.number().nullable(),
  mime_type: nullableString,
  created_at: isoDate,
});

export const PaginatedAssetsSchema = z.object({
  data: z.array(AssetSchema),
  pagination: z.unknown(),
});

export const AssetDownloadSchema = z.object({
  url: z.string().url(),
  expires_at: isoDate,
});

// ── Dashboard ─────────────────────────────────────────────────────────────────

export const DashboardStatsSchema = z.object({
  live_channels: z.number().int().nonnegative(),
  clips_today: z.number().int().nonnegative(),
  storage_used_gb: z.number().nonnegative(),
  jobs_pending: z.number().int().nonnegative(),
});

// ── Auth / user ───────────────────────────────────────────────────────────────

export const UserProfileSchema = z.object({
  id: uuid,
  email: z.string().email(),
  display_name: z.string().nullable().optional(),
  role: z.string().optional(),
  created_at: isoDate.optional(),
});

// ── Generic simple responses ──────────────────────────────────────────────────

export const DeletedResponseSchema = z.object({ deleted: z.boolean() });
export const RotatedResponseSchema = z.object({ rotated: z.boolean() });

// ── Type exports (inferred from schemas) ──────────────────────────────────────
// Use these instead of manually-written interfaces to keep types and schemas in sync.

export type StreamActualState = z.infer<typeof StreamActualStateSchema>;
export type StreamDesiredState = z.infer<typeof StreamDesiredStateSchema>;
export type Stream = z.infer<typeof StreamSchema>;
export type CreatedStream = z.infer<typeof CreatedStreamSchema>;
export type PaginatedStreams = z.infer<typeof PaginatedStreamsSchema>;
export type RotateKeyResponse = z.infer<typeof RotateKeyResponseSchema>;
export type OrgQuota = z.infer<typeof OrgQuotaSchema>;

export type ClipStatus = z.infer<typeof ClipStatusSchema>;
export type Clip = z.infer<typeof ClipSchema>;
export type PaginatedClips = z.infer<typeof PaginatedClipsSchema>;
export type CreateClipResponse = z.infer<typeof CreateClipResponseSchema>;
export type ClipMarker = z.infer<typeof ClipMarkerSchema>;
export type ProcessingJob = z.infer<typeof ProcessingJobSchema>;

export type DestinationPlatform = z.infer<typeof DestinationPlatformSchema>;
export type DestinationStatus = z.infer<typeof DestinationStatusSchema>;
export type Destination = z.infer<typeof DestinationSchema>;
export type PaginatedDestinations = z.infer<typeof PaginatedDestinationsSchema>;

export type PublishingJobStatus = z.infer<typeof PublishingJobStatusSchema>;
export type Platform = z.infer<typeof PlatformSchema>;
export type PublishingJob = z.infer<typeof PublishingJobSchema>;
export type ListPublishingJobsResponse = z.infer<
  typeof ListPublishingJobsResponseSchema
>;

export type Asset = z.infer<typeof AssetSchema>;
export type DashboardStats = z.infer<typeof DashboardStatsSchema>;
