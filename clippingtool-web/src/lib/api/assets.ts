/**
 * Assets API — all responses Zod-validated at the network boundary.
 * Types are inferred from schemas; do not write them manually.
 */
import { getV, postV } from "./client";
import {
  AssetSchema,
  PaginatedAssetsSchema,
  AssetDownloadSchema,
} from "./schemas";

// Re-export inferred types
export type { Asset } from "./schemas";

export const assetsApi = {
  list: (orgId: string) =>
    getV(`/v1/organizations/${orgId}/assets`, PaginatedAssetsSchema),

  get: (orgId: string, assetId: string) =>
    getV(`/v1/organizations/${orgId}/assets/${assetId}`, AssetSchema),

  /** Get a time-limited presigned download URL for this asset. */
  getDownloadUrl: (orgId: string, assetId: string) =>
    postV(
      `/v1/organizations/${orgId}/assets/${assetId}/download-url`,
      AssetDownloadSchema,
    ),
};
