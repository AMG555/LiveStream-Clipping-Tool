/**
 * Notifications store.
 *
 * Manages in-app toast notifications (transient) and unread notification
 * count from the SSE stream.
 *
 * Fix applied: removed arrow-function shorthand helpers that used `this` —
 * arrow functions do not bind `this`, causing runtime errors.
 * All methods are now regular function properties.
 */

import { writable } from "svelte/store";

export type NotificationSeverity = "info" | "success" | "warning" | "error";

export interface ToastNotification {
  id: string;
  severity: NotificationSeverity;
  message: string;
  /** Auto-dismiss after ms. Default: 5000. Use 0 for persistent. */
  duration: number;
}

function createNotificationStore() {
  const { subscribe, update } = writable<ToastNotification[]>([]);
  let counter = 0;

  const store = {
    subscribe,

    push(
      severity: NotificationSeverity,
      message: string,
      duration = 5000,
    ): string {
      const id = `n-${++counter}`;
      update((ns) => [...ns, { id, severity, message, duration }]);
      if (duration > 0) {
        setTimeout(() => store.dismiss(id), duration);
      }
      return id;
    },

    dismiss(id: string): void {
      update((ns) => ns.filter((n) => n.id !== id));
    },

    /** Push a success toast (auto-dismisses after 5s). */
    success(message: string): string {
      return store.push("success", message);
    },

    /** Push an info toast (auto-dismisses after 5s). */
    info(message: string): string {
      return store.push("info", message);
    },

    /** Push a warning toast (auto-dismisses after 8s). */
    warn(message: string): string {
      return store.push("warning", message, 8000);
    },

    /** Push a persistent error toast (must be dismissed manually). */
    error(message: string): string {
      return store.push("error", message, 0);
    },
  };

  return store;
}

export const notifications = createNotificationStore();
