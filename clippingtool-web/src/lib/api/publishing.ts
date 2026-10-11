/**
 * Publishing API client — all responses Zod-validated at the network boundary.
 * Types are inferred from schemas; do not write them manually.
 */
import { getV, postV } from "./client";
import {
  PublishingJobSchema,
  ListPublishingJobsResponseSchema,
} from "./schemas";

// Re-export inferred types for use across the app
export type {
  PublishingJob,
  PublishingJobStatus,
  Platform,
  ListPublishingJobsResponse,
} from "./schemas";

export interface CreatePublishingJobRequest {
  organization_id: string;
  clip_id: string;
  destination_id: string;
  /** ISO 8601 datetime. Null = publish immediately. */
  scheduled_at?: string | null;
}

export const publishingApi = {
  /**
   * List publishing jobs for an organization.
   * Results are newest-first, paginated.
   */
  list: (orgId: string, limit = 50, offset = 0) =>
    getV(
      `/v1/publishing?organization_id=${encodeURIComponent(orgId)}&limit=${limit}&offset=${offset}`,
      ListPublishingJobsResponseSchema,
    ),

  /**
   * Create a new publishing job.
   * Requires the caller to have at least the Publisher role in the organization.
   */
  create: (req: CreatePublishingJobRequest) =>
    postV("/v1/publishing", PublishingJobSchema, req),

  /**
   * Fetch a single publishing job by ID.
   * Returns 404 if the job does not exist or belongs to a different organization.
   */
  get: (jobId: string) =>
    getV(`/v1/publishing/${encodeURIComponent(jobId)}`, PublishingJobSchema),
};
