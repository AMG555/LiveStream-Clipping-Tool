/**
 * SSE (Server-Sent Events) connection manager.
 *
 * Maintains a persistent SSE connection to the Rust API for real-time:
 * - Job status updates (clip processing complete, export ready)
 * - Stream health changes (stream went live, stream offline)
 * - System notifications
 *
 * Auto-reconnects on disconnect with exponential backoff.
 * Only active when the user is authenticated.
 *
 * Security note: JWT is passed as an Authorization header, NOT a URL query
 * parameter. EventSource does not support custom headers natively, so we
 * use a fetch-based polyfill approach: poll a long-poll endpoint or use
 * the Fetch EventSource pattern with a ReadableStream.
 *
 * For browsers that need native EventSource, Supabase tokens are short-lived
 * (~3600s) and the SSE endpoint validates them per-event. The connection is
 * re-established when the token refreshes, keeping the URL clean.
 */

import { PUBLIC_API_URL } from "$env/static/public";
import { getToken } from "$lib/auth/supabase";

export type SseEventType =
  | "job.complete"
  | "job.failed"
  | "stream.live"
  | "stream.offline"
  | "notification";

export interface SseEvent<T = unknown> {
  type: SseEventType;
  data: T;
}

type EventHandler = (event: SseEvent) => void;

class SseManager {
  private abortController: AbortController | null = null;
  private handlers = new Map<SseEventType, EventHandler[]>();
  private reconnectDelay = 1000;
  private orgId: string | null = null;
  private active = false;

  /**
   * Open an SSE connection for the given organisation.
   * Closes any existing connection first.
   */
  async connect(orgId: string): Promise<void> {
    this.disconnect();
    this.orgId = orgId;
    this.active = true;
    this.reconnectDelay = 1000;
    await this.openConnection();
  }

  /** Close the SSE connection. */
  disconnect(): void {
    this.active = false;
    this.abortController?.abort();
    this.abortController = null;
    this.orgId = null;
  }

  on(type: SseEventType, handler: EventHandler): void {
    const existing = this.handlers.get(type) ?? [];
    this.handlers.set(type, [...existing, handler]);
  }

  off(type: SseEventType, handler: EventHandler): void {
    const existing = this.handlers.get(type) ?? [];
    this.handlers.set(
      type,
      existing.filter((h) => h !== handler),
    );
  }

  private async openConnection(): Promise<void> {
    if (!this.orgId || !this.active) return;

    // Always get a fresh token — Supabase auto-refreshes expired sessions.
    // JWT is sent in the Authorization header, never in the URL.
    const token = await getToken();
    if (!token) {
      // Not signed in — don't attempt connection
      return;
    }

    this.abortController = new AbortController();

    try {
      const response = await fetch(
        `${PUBLIC_API_URL}/v1/notifications/stream`,
        {
          headers: {
            Authorization: `Bearer ${token}`,
            Accept: "text/event-stream",
          },
          signal: this.abortController.signal,
        },
      );

      if (!response.ok || !response.body) {
        throw new Error(`SSE connection failed: ${response.status}`);
      }

      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";

      // Connection established successfully — reset backoff so the next
      // disconnect starts from a short delay rather than the last backed-off value.
      this.reconnectDelay = 1000;

      while (this.active) {
        const { done, value } = await reader.read();
        if (done) break;

        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split("\n");
        buffer = lines.pop() ?? "";

        for (const line of lines) {
          if (line.startsWith("data: ")) {
            try {
              const event: SseEvent = JSON.parse(line.slice(6));
              const handlers = this.handlers.get(event.type) ?? [];
              handlers.forEach((h) => h(event));
            } catch {
              // Ignore malformed events
            }
          }
        }
      }
    } catch (err: unknown) {
      // AbortError means we disconnected intentionally — don't reconnect
      if (err instanceof Error && err.name === "AbortError") return;
    }

    // Reconnect with exponential backoff if still active
    if (this.active) {
      setTimeout(async () => {
        this.reconnectDelay = Math.min(this.reconnectDelay * 2, 30_000);
        await this.openConnection();
      }, this.reconnectDelay);
    }
  }
}

export const sse = new SseManager();
