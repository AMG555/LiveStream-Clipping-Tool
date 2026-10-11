/**
 * Clips API — all responses Zod-validated at the network boundary.
 * Types are inferred from schemas; do not write them manually.
 */
import { z } from "zod";
import { getV, postV, patchV, delV } from "./client";
import {
  ClipSchema,
  PaginatedClipsSchema,
  CreateClipResponseSchema,
  ClipDownloadSchema,
  ClipThumbnailSchema,
  ClipMarkerSchema,
  DeletedResponseSchema,
} from "./schemas";

// ── Inline schemas for endpoints with unique response shapes ──────────────────

const CreateMarkerResponseSchema = z.object({
  marker_id: z.string(),
  stream_id: z.string().uuid(),
  marked_at: z.string().datetime({ offset: true }),
  message: z.string(),
});

const ListMarkersResponseSchema = z.object({
  data: z.array(ClipMarkerSchema),
});

const StopMarkerResponseSchema = z.object({
  marker_id: z.string(),
  status: z.string(),
  marked_at: z.string().datetime({ offset: true }),
  stopped_at: z.string().datetime({ offset: true }),
  clip_id: z.string().uuid().nullable(),
  message: z.string(),
});

const ExportClipResponseSchema = z.object({
  clip_id: z.string().uuid(),
  job_id: z.string().uuid(),
  queue: z.string(),
  status: z.string(),
  message: z.string(),
});

// Re-export inferred types for use across the app
export type {
  Clip,
  ClipStatus,
  PaginatedClips,
  CreateClipResponse,
  ClipMarker,
  ProcessingJob,
} from "./schemas";

// ── Input types (request bodies — not validated by Zod, only sent) ────────────

// ── Mode 1: wall-clock range ──────────────────────────────────────────────────

export interface CreateClipRangeInput {
  organization_id: string;
  title: string;
  source_stream_id?: string;
  source_asset_id?: string;
  start_time: string; // ISO 8601 UTC
  end_time: string; // ISO 8601 UTC
  needs_transcode?: boolean;
  high_priority?: boolean;
}

// ── Mode 2: last N seconds ────────────────────────────────────────────────────

export interface CreateClipLastNInput {
  organization_id: string;
  title: string;
  source_stream_id: string;
  duration_secs: number; // 5–7200
  high_priority?: boolean;
}

// ── Mode 3/4: live markers ────────────────────────────────────────────────────

export interface CreateMarkerInput {
  organization_id: string;
  source_stream_id: string;
  label?: string;
}

export interface StopMarkerInput {
  organization_id: string;
  title: string;
  create_clip?: boolean; // default: true
  high_priority?: boolean;
}

export interface TextOverlayConfig {
  text: string;
  font_size?: number;
  color?: string;
  position?: 'top' | 'center' | 'bottom';
  background_opacity?: number;
}

export interface ExportClipInput {
  branding_preset_id?: string;
  aspect_ratio?: "16:9" | "9:16" | "1:1" | "4:3";
  crop_filter?: string;
  text_overlay?: TextOverlayConfig;
  logo_key?: string;
  logo_position?: "top_left" | "top_right" | "bottom_left" | "bottom_right";
}

// ── API client ────────────────────────────────────────────────────────────────

export const clipsApi = {
  /**
   * List clips for an organization.
   * Backend: GET /v1/clips?organization_id=<id>
   */
  list: (orgId: string, limit = 50, offset = 0, status?: string) => {
    const params = new URLSearchParams({
      organization_id: orgId,
      limit: String(limit),
      offset: String(offset),
    });
    if (status) params.set("status", status);
    return getV(`/v1/clips?${params}`, PaginatedClipsSchema);
  },

  /**
   * Get a single clip by ID.
   * Backend: GET /v1/clips/:id
   */
  get: (clipId: string) => getV(`/v1/clips/${clipId}`, ClipSchema),

  /**
   * Mode 1: Create clip from explicit wall-clock time range.
   * Backend: POST /v1/clips
   */
  createRange: (input: CreateClipRangeInput) =>
    postV(`/v1/clips`, CreateClipResponseSchema, input),

  /**
   * Mode 2: Clip the last N seconds from the live edge.
   * Backend: POST /v1/clips/last-n
   */
  createLastN: (input: CreateClipLastNInput) =>
    postV(`/v1/clips/last-n`, CreateClipResponseSchema, input),

  /**
   * Mode 3: Start a live clip marker (in-point).
   * Backend: POST /v1/clips/markers
   */
  createMarker: (input: CreateMarkerInput) =>
    postV(`/v1/clips/markers`, CreateMarkerResponseSchema, input),

  /**
   * List open markers for an organization.
   * Backend: GET /v1/clips/markers?organization_id=<id>
   */
  listMarkers: (orgId: string) =>
    getV(
      `/v1/clips/markers?organization_id=${orgId}`,
      ListMarkersResponseSchema,
    ),

  /**
   * Mode 4: Stop a live clip marker (out-point) and create a clip.
   * Backend: POST /v1/clips/markers/:id/stop
   */
  stopMarker: (markerId: string, input: StopMarkerInput) =>
    postV(
      `/v1/clips/markers/${markerId}/stop`,
      StopMarkerResponseSchema,
      input,
    ),

  /**
   * Update clip title with optimistic locking.
   * Send the current `version` — 409 if another editor saved first.
   * Backend: PATCH /v1/clips/:id
   */
  update: (clipId: string, title: string, version: number) =>
    patchV(`/v1/clips/${clipId}`, ClipSchema, { title, version }),

  /**
   * Soft-delete a clip.
   * Backend: DELETE /v1/clips/:id
   */
  delete: (clipId: string) =>
    delV(`/v1/clips/${clipId}`, DeletedResponseSchema),

  /**
   * Mode 5: Re-encode an existing clip with transforms (crop/logo/captions).
   * Backend: POST /v1/clips/:id/export
   */
  export: (clipId: string, input?: ExportClipInput) =>
    postV(`/v1/clips/${clipId}/export`, ExportClipResponseSchema, input),

  /**
   * Get a time-limited presigned download URL for a ready clip.
   * The URL expires in 1 hour. Use for the download button and video player src.
   * Backend: GET /v1/clips/:id/download
   *
   * Only available when clip.status === 'ready'.
   * Returns 422 if the clip is not yet ready.
   */
  download: (clipId: string) =>
    getV(`/v1/clips/${clipId}/download`, ClipDownloadSchema),

  /**
   * Get a 15-minute presigned URL for the clip's thumbnail JPG.
   * Backend: GET /v1/clips/:id/thumbnail
   *
   * Only available when clip.status === 'ready' (output_key must be set).
   * The thumbnail key is derived from output_key by the API:
   *   output.mp4 → output_thumb.jpg
   */
  thumbnail: (clipId: string) =>
    getV(`/v1/clips/${clipId}/thumbnail`, ClipThumbnailSchema),

  /**
   * Batch-fetch presigned thumbnail URLs for up to 50 clip IDs.
   * Backend: POST /v1/clips/thumbnails/batch
   *
   * Prefer this over calling thumbnail() in a loop when rendering a grid.
   * Clips that are not ready or not found are silently omitted from the response.
   */
  batchThumbnails: (clipIds: string[]) =>
    postV(
      `/v1/clips/thumbnails/batch`,
      z.object({
        thumbnails: z.array(
          z.object({
            clip_id: z.string(),
            url: z.string().url(),
            expires_in: z.number().int().positive(),
          }),
        ),
      }),
      { clip_ids: clipIds },
    ),
};
