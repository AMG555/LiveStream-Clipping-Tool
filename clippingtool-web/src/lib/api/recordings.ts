import { z } from "zod";
import { getV } from "./client";

export const RecordingSegmentSchema = z.object({
  id: z.string().uuid(),
  stream_id: z.string().uuid(),
  media_node_id: z.string().uuid().nullable().optional(),
  start_time: z.string(),
  end_time: z.string(),
  duration_ms: z.number(),
  storage_path: z.string(),
  size_bytes: z.number().nullable().optional(),
  status: z.string(),
  created_at: z.string(),
});

export const PaginatedRecordingsSchema = z.object({
  data: z.array(RecordingSegmentSchema),
  limit: z.number(),
  offset: z.number(),
});

export type RecordingSegment = z.infer<typeof RecordingSegmentSchema>;
export type PaginatedRecordings = z.infer<typeof PaginatedRecordingsSchema>;

export const recordingsApi = {
  list: (streamId: string, limit = 500, offset = 0) =>
    getV(
      `/v1/recordings?stream_id=${streamId}&limit=${limit}&offset=${offset}`,
      PaginatedRecordingsSchema,
    ),
};
