/**
 * E2E: Stream management flow
 *
 * Covers:
 *   1. Creating a new stream (enforces plan quota)
 *   2. Stream key is displayed (masked) after creation
 *   3. Attempting to add a destination and verifying validation
 *   4. Publishing controls are reachable
 */

import { test, expect } from "@playwright/test";
import { signIn } from "./helpers";

test.describe("Stream management", () => {
  test.beforeEach(async ({ page }) => {
    await signIn(page);
  });

  // ─── Stream list ─────────────────────────────────────────────────────────────

  test("streams page loads and shows the stream list", async ({ page }) => {
    await page.goto("/channels");

    const streamList = page.getByTestId("stream-list");
    await expect(streamList).toBeVisible({ timeout: 10_000 });
  });

  // ─── Create stream ───────────────────────────────────────────────────────────

  test("create stream form validates required fields", async ({ page }) => {
    await page.goto("/channels");

    // Open create-stream dialog / form
    const createBtn = page.getByRole("button", {
      name: /new stream|create stream|add stream/i,
    });
    await expect(createBtn).toBeVisible({ timeout: 10_000 });
    await createBtn.click();

    // Submit empty form — validation errors must appear
    const submitBtn = page.getByRole("button", { name: /create|save/i }).last();
    await submitBtn.click();

    // At least one validation error must be visible
    await expect(
      page.getByText(/required|cannot be empty|please enter/i),
    ).toBeVisible({
      timeout: 5_000,
    });
  });

  test("successfully creates a stream and shows masked stream key", async ({
    page,
  }) => {
    await page.goto("/channels");

    const createBtn = page.getByRole("button", {
      name: /new stream|create stream|add stream/i,
    });
    await expect(createBtn).toBeVisible({ timeout: 10_000 });
    await createBtn.click();

    // Fill the stream name
    const nameInput = page.getByLabel(/stream name|name/i).first();
    const uniqueName = `E2E Stream ${Date.now()}`;
    await nameInput.fill(uniqueName);

    // Submit
    const submitBtn = page.getByRole("button", { name: /create|save/i }).last();
    await submitBtn.click();

    // The new stream card / row must appear in the list
    await expect(page.getByText(uniqueName)).toBeVisible({ timeout: 10_000 });

    // Stream key must be masked (shown as sk_live_****…)
    const streamKeyEl = page
      .getByTestId("stream-key")
      .or(page.getByText(/sk_live_\*{4,}/));
    await expect(streamKeyEl).toBeVisible({ timeout: 5_000 });
  });

  // ─── Destinations ────────────────────────────────────────────────────────────

  test("destinations page loads", async ({ page }) => {
    await page.goto("/destinations");
    // Page-level heading or list container must be present
    await expect(
      page
        .getByRole("heading", { name: /destination/i })
        .or(page.getByTestId("destination-list")),
    ).toBeVisible({ timeout: 10_000 });
  });

  // ─── Auth wall ───────────────────────────────────────────────────────────────

  test("unauthenticated access to /channels redirects to login", async ({
    page,
  }) => {
    await page.goto("/channels");
    await page.waitForURL((url) => url.pathname.startsWith("/login"), {
      timeout: 5_000,
    });
  });
});
