//! Job processor: deserializes job envelopes and dispatches to the correct handler.

use anyhow::{Context, Result};
use std::sync::Arc;
use tracing::{error, info, instrument, warn};

use crate::{
    config::Config,
    ffmpeg::{
        clip_copy::run_clip_copy,
        clip_transcode::run_clip_transcode,
        thumbnail::run_thumbnail,
        publishing::{run_publishing, PublishingPayload},
    },
    storage::r2::R2Client,
    jobs::types::{
        ClipCopyPayload, ClipTranscodePayload, JobEnvelope, ThumbnailPayload, WebhookPayload,
    },
};

/// Process a single job envelope from any queue.
#[instrument(skip(envelope, r2, cfg), fields(
    trace_id  = envelope.trace_id.as_deref().unwrap_or("none"),
    job_id    = %envelope.job_id,
    job_type  = %envelope.job_type,
    org_id    = %envelope.organization_id,
    attempt   = envelope.attempts,
))]
pub async fn process_job(
    envelope: JobEnvelope,
    r2:       Arc<R2Client>,
    cfg:      Arc<Config>,
) -> Result<()> {
    let start_instant = std::time::Instant::now();
    let queue_dwell_ms = chrono::DateTime::parse_from_rfc3339(&envelope.enqueued_at)
        .ok()
        .map(|enq| (chrono::Utc::now() - enq.with_timezone(&chrono::Utc)).num_milliseconds())
        .unwrap_or(0);

    info!(
        trace_id       = envelope.trace_id.as_deref().unwrap_or("none"),
        queue_dwell_ms = queue_dwell_ms,
        "processing job started"
    );

    let result = match envelope.job_type.as_str() {
        "clip_copy" => {
            let payload: ClipCopyPayload = serde_json::from_value(envelope.payload.clone())
                .context("failed to deserialize clip_copy payload")?;
            run_clip_copy(payload, envelope.job_id, &r2, &cfg).await
        }
        "clip_transcode" => {
            let payload: ClipTranscodePayload = serde_json::from_value(envelope.payload.clone())
                .context("failed to deserialize clip_transcode payload")?;
            run_clip_transcode(payload, envelope.job_id, &r2, &cfg).await
        }
        "thumbnail" => {
            let payload: ThumbnailPayload = serde_json::from_value(envelope.payload.clone())
                .context("failed to deserialize thumbnail payload")?;
            run_thumbnail(payload, &r2, &cfg).await
        }
        "webhook" => {
            let payload: WebhookPayload = serde_json::from_value(envelope.payload.clone())
                .context("failed to deserialize webhook payload")?;
            deliver_webhook(payload).await
        }
        "publishing" => {
            let payload: PublishingPayload = serde_json::from_value(envelope.payload.clone())
                .context("failed to deserialize publishing payload")?;
            run_publishing(payload, &cfg).await
        }
        unknown => {
            warn!(job_type = unknown, "unknown job type — skipping");
            Ok(())
        }
    };

    let duration_ms = start_instant.elapsed().as_millis();
    let total_latency_ms = queue_dwell_ms + duration_ms as i64;

    match &result {
        Ok(_)  => info!(
            trace_id            = envelope.trace_id.as_deref().unwrap_or("none"),
            duration_ms         = duration_ms,
            queue_dwell_ms      = queue_dwell_ms,
            total_turnaround_ms = total_latency_ms,
            "job completed successfully"
        ),
        Err(e) => error!(
            trace_id            = envelope.trace_id.as_deref().unwrap_or("none"),
            duration_ms         = duration_ms,
            queue_dwell_ms      = queue_dwell_ms,
            total_turnaround_ms = total_latency_ms,
            error               = %e,
            "job failed"
        ),
    }

    result
}

/// Deliver a webhook to a customer endpoint.
/// Signs the payload with HMAC-SHA256 using the organization's signing secret.
async fn deliver_webhook(payload: WebhookPayload) -> Result<()> {
    use hmac::{Hmac, Mac};
    use sha2::Sha256;

    let body = serde_json::to_string(&payload.payload)?;

    // Build signature: HMAC-SHA256(signing_secret, body)
    let mut mac = Hmac::<Sha256>::new_from_slice(payload.signing_secret.as_bytes())
        .context("webhook: invalid signing secret")?;
    mac.update(body.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;

    let resp = client
        .post(&payload.endpoint_url)
        .header("Content-Type", "application/json")
        .header("X-ClippingTool-Signature", format!("sha256={}", signature))
        .header("X-ClippingTool-Event", &payload.event_type)
        .body(body)
        .send()
        .await
        .context("webhook: HTTP request failed")?;

    if !resp.status().is_success() {
        let status = resp.status();
        let body   = resp.text().await.unwrap_or_default();
        anyhow::bail!("webhook delivery failed: HTTP {} — {}", status, body);
    }

    info!(
        event_type   = %payload.event_type,
        endpoint_url = %payload.endpoint_url,
        "webhook delivered"
    );

    Ok(())
}
