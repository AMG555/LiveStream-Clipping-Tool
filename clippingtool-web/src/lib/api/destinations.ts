/**
 * Destinations API — all responses Zod-validated at the network boundary.
 * Types are inferred from schemas; do not write them manually.
 */
import { getV, postV, patchV, delV } from "./client";
import {
  DestinationSchema,
  PaginatedDestinationsSchema,
  DeletedResponseSchema,
  RotatedResponseSchema,
} from "./schemas";

// Re-export inferred types for use across the app
export type {
  Destination,
  DestinationPlatform,
  DestinationStatus,
  PaginatedDestinations,
} from "./schemas";

export interface CreateDestinationInput {
  organization_id: string;
  name: string;
  platform: "youtube" | "facebook" | "twitch" | "rtmp_custom";
  /** RTMP ingest URL for this destination. Stored encrypted at rest. NEVER returned. */
  rtmp_url?: string;
  /** Stream key for the destination. Stored encrypted at rest. NEVER returned. */
  stream_key_secret?: string;
}

export const destinationsApi = {
  /**
   * List destinations for an organization.
   * Backend: GET /v1/destinations?organization_id=<id>
   * Note: credentials (rtmp_url, stream_key) are NEVER returned — metadata only.
   */
  list: (orgId: string, limit = 50, offset = 0) =>
    getV(
      `/v1/destinations?organization_id=${orgId}&limit=${limit}&offset=${offset}`,
      PaginatedDestinationsSchema,
    ),

  /**
   * Get a single destination.
   * Backend: GET /v1/destinations/:id
   * Note: credentials are NEVER returned.
   */
  get: (destinationId: string) =>
    getV(`/v1/destinations/${destinationId}`, DestinationSchema),

  /**
   * Create a new destination.
   * Backend: POST /v1/destinations
   * Credentials (rtmp_url, stream_key_secret) are stored encrypted at rest.
   * They are NOT echoed back in the response — store them before submitting.
   */
  create: (input: CreateDestinationInput) =>
    postV(`/v1/destinations`, DestinationSchema, input),

  /**
   * Update destination name.
   * Backend: PATCH /v1/destinations/:id
   */
  update: (destinationId: string, name: string) =>
    patchV(`/v1/destinations/${destinationId}`, DestinationSchema, { name }),

  /**
   * Update (rotate) RTMP URL and/or stream key for an existing destination.
   * Backend: POST /v1/destinations/:id/credentials
   * Omit a field to leave that credential unchanged.
   */
  rotateCredentials: (
    destinationId: string,
    input: { rtmp_url?: string; stream_key_secret?: string },
  ) =>
    postV(
      `/v1/destinations/${destinationId}/credentials`,
      RotatedResponseSchema,
      input,
    ),

  /**
   * Soft-delete a destination.
   * Backend: DELETE /v1/destinations/:id
   */
  delete: (destinationId: string) =>
    delV(`/v1/destinations/${destinationId}`, DeletedResponseSchema),
};
