/**
 * Streams API — all responses Zod-validated at the network boundary.
 * Types are inferred from schemas; do not write them manually.
 */
import { z } from "zod";
import { getV, postV, patchV, delV, get_, post, del } from "./client";
import {
  StreamSchema,
  CreatedStreamSchema,
  PaginatedStreamsSchema,
  RotateKeyResponseSchema,
  OrgQuotaSchema,
  DeletedResponseSchema,
} from "./schemas";

// ── Stream Destination types ───────────────────────────────────────────────────

const StreamDestinationSchema = z.object({
  id: z.string().uuid(),
  destination_id: z.string().uuid(),
  name: z.string(),
  platform: z.string(),
  status: z.string(),
  enabled: z.boolean(),
  created_at: z.string(),
});

const StreamDestinationListSchema = z.object({
  data: z.array(StreamDestinationSchema),
});

export type StreamDestination = z.infer<typeof StreamDestinationSchema>;

// Re-export inferred types for use across the app
export type {
  Stream,
  CreatedStream,
  PaginatedStreams,
  RotateKeyResponse,
  OrgQuota,
  StreamActualState,
  StreamDesiredState,
} from "./schemas";

export interface CreateStreamInput {
  organization_id: string;
  name: string;
  preferred_region?: string;
  enable_recording?: boolean;
}

export interface SetStreamKeyRequest {
  /** Provide a custom key, or omit to generate a new random one. */
  stream_key?: string;
}

export const streamsApi = {
  /**
   * List streams for an organization.
   * Backend: GET /v1/streams?organization_id=<id>&limit=<n>&offset=<n>
   */
  list: (orgId: string, limit = 50, offset = 0) =>
    getV(
      `/v1/streams?organization_id=${orgId}&limit=${limit}&offset=${offset}`,
      PaginatedStreamsSchema,
    ),

  /**
   * Get a single stream by ID.
   * Backend: GET /v1/streams/:id
   */
  get: (streamId: string) => getV(`/v1/streams/${streamId}`, StreamSchema),

  /**
   * Create a new stream.
   * The full stream_key is included in the response ONCE — store it immediately.
   * Backend: POST /v1/streams
   */
  create: (input: CreateStreamInput) =>
    postV(`/v1/streams`, CreatedStreamSchema, input),

  /**
   * Update stream name.
   * Backend: PATCH /v1/streams/:id
   */
  update: (streamId: string, name: string) =>
    patchV(`/v1/streams/${streamId}`, StreamSchema, { name }),

  /**
   * Soft-delete a stream.
   * Backend: DELETE /v1/streams/:id
   */
  delete: (streamId: string) =>
    delV(`/v1/streams/${streamId}`, DeletedResponseSchema),

  /**
   * Set desired_state = 'live' — starts the reconciler toward live state.
   * Backend: POST /v1/streams/:id/start
   */
  start: (streamId: string) =>
    post<{
      id: string;
      desired_state: string;
      actual_state: string;
      message: string;
    }>(`/v1/streams/${streamId}/start`),

  /**
   * Set desired_state = 'stopped' — reconciler will stop the stream.
   * Backend: POST /v1/streams/:id/stop
   */
  stop: (streamId: string) =>
    post<{
      id: string;
      desired_state: string;
      actual_state: string;
      message: string;
    }>(`/v1/streams/${streamId}/stop`),

  /**
   * Rotate or manually set the RTMP/SRT stream key.
   * Pass { stream_key: "value" } to use a custom key, or omit to generate a random one.
   * The new stream_key is included in the response — store it immediately.
   * Any active encoder using the old key will be disconnected.
   * Backend: POST /v1/streams/:id/rotate-key
   */
  rotateKey: (streamId: string, body?: SetStreamKeyRequest) =>
    postV(`/v1/streams/${streamId}/rotate-key`, RotateKeyResponseSchema, body),

  /**
   * Get quota usage for an organization.
   * Backend: GET /v1/organizations/:id/quota
   */
  getQuota: (orgId: string) =>
    getV(`/v1/organizations/${orgId}/quota`, OrgQuotaSchema),

  // ── Restream destinations ─────────────────────────────────────────────────

  /**
   * List destinations linked to a stream for live restreaming.
   * Backend: GET /v1/streams/:id/destinations
   */
  listDestinations: (streamId: string) =>
    getV(`/v1/streams/${streamId}/destinations`, StreamDestinationListSchema),

  /**
   * Link a destination to a stream (enable restreaming).
   * Backend: POST /v1/streams/:id/destinations
   */
  addDestination: (streamId: string, destinationId: string) =>
    postV(`/v1/streams/${streamId}/destinations`, z.any(), {
      destination_id: destinationId,
    }),

  /**
   * Unlink a destination from a stream.
   * Backend: DELETE /v1/streams/:id/destinations/:dest_id
   */
  removeDestination: (streamId: string, destinationId: string) =>
    delV(
      `/v1/streams/${streamId}/destinations/${destinationId}`,
      DeletedResponseSchema,
    ),
};
