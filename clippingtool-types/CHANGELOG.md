# Changelog

All notable changes to `clippingtool-types` are documented here.

Format: [Semantic Versioning](https://semver.org/)

**Breaking changes are marked with ⚠️ BREAKING.**
Before deploying a breaking change, drain all affected Redis queues.

---

## [Unreleased]

_No unreleased changes._

---

## [0.1.0] — Initial release

### Added
- `ids`: `OrganizationId`, `UserId`, `StreamId`, `RecordingId`, `AssetId`, `ClipId`,
  `ClipVersionId`, `DestinationId`, `JobId`, `MediaNodeId`, `WorkerId` newtype wrappers
- `queues`: Queue name constants for all 5 queues + `ALL_QUEUES` slice
- `errors`: `ErrorCode` enum with authentication, authorization, validation, and business logic codes
- `api`: `ApiResponse<T>`, `ApiErrorResponse`, `ApiError`, `PaginatedResponse<T>`, `PaginationMeta`
- `jobs`: `ClipCopyJob`, `ClipTranscodeJob` + `TranscodeOptions`, `ThumbnailJob`,
  `MediaProcessingJob` + `ProcessingOperation`, `PublishingJob` + `PublishingAction`
- `jobs`: `JobPayload` discriminated union, `JobPriority` enum
