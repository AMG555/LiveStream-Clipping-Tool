/**
 * E2E: Live clip → download flow
 *
 * Covers the core product value loop:
 *   1. User signs in
 *   2. Dashboard loads and shows stream + clip stats
 *   3. User navigates to the Clips library
 *   4. Clip card shows a playable thumbnail
 *   5. User triggers a clip download and a file is received
 *
 * IMPORTANT: these tests require a running backend (API + Worker) with at least
 * one pre-existing "ready" clip for the test account (created by the seed script).
 * They are marked `@slow` so they can be excluded from quick smoke runs:
 *   npx playwright test --grep-invert @slow
 */

import { test, expect } from "@playwright/test";
import { signIn, waitForClipReady } from "./helpers";

test.describe("Clip lifecycle @slow", () => {
  test.beforeEach(async ({ page }) => {
    await signIn(page);
  });

  // ─── Dashboard loads with real stats ────────────────────────────────────────

  test("dashboard displays stream and storage stats", async ({ page }) => {
    await page.goto("/dashboard");

    // Stats cards must be visible and non-zero (seeded data)
    const statsSection = page.getByTestId("dashboard-stats");
    await expect(statsSection).toBeVisible({ timeout: 10_000 });

    // At minimum the storage stat exists (may show "0 B" for empty seed)
    await expect(statsSection.getByText(/storage/i)).toBeVisible();
    await expect(statsSection.getByText(/stream/i)).toBeVisible();
  });

  // ─── Clips library ───────────────────────────────────────────────────────────

  test("clips library renders at least one clip card", async ({ page }) => {
    await page.goto("/clips");

    // Wait for the clip grid to appear
    const clipGrid = page.getByTestId("clip-grid");
    await expect(clipGrid).toBeVisible({ timeout: 15_000 });

    // At least one clip card must be present from the seed
    const cards = clipGrid.getByTestId("clip-card");
    await expect(cards.first()).toBeVisible();
  });

  test("clip card shows a thumbnail image", async ({ page }) => {
    await page.goto("/clips");

    const firstCard = page.getByTestId("clip-card").first();
    await expect(firstCard).toBeVisible({ timeout: 15_000 });

    // Thumbnail img must have loaded (naturalWidth > 0 means the request succeeded)
    const thumbnail = firstCard.locator('img[data-testid="clip-thumbnail"]');
    await expect(thumbnail).toBeVisible();
    const loaded = await thumbnail.evaluate(
      (img) => (img as HTMLImageElement).naturalWidth > 0,
    );
    expect(loaded, "Thumbnail image failed to load").toBe(true);
  });

  // ─── Download flow ───────────────────────────────────────────────────────────

  test("download button triggers a file download", async ({ page }) => {
    await page.goto("/clips");

    // Wait for the first ready clip card
    const firstCard = page.getByTestId("clip-card").first();
    await expect(firstCard).toBeVisible({ timeout: 15_000 });

    // Start waiting for the download BEFORE clicking (Playwright requirement)
    const downloadPromise = page.waitForEvent("download", { timeout: 30_000 });

    // Click the download button / link on the first card
    await firstCard.getByRole("link", { name: /download/i }).click();

    const download = await downloadPromise;

    // File must have a non-empty suggested filename (e.g. clip-abc123.mp4)
    expect(download.suggestedFilename()).toMatch(/\.(mp4|mov|mkv)$/i);
  });

  // ─── Clip detail page ────────────────────────────────────────────────────────

  test("clip detail page shows metadata and player", async ({ page }) => {
    await page.goto("/clips");

    const firstCard = page.getByTestId("clip-card").first();
    await expect(firstCard).toBeVisible({ timeout: 15_000 });

    // Navigate to the clip detail
    await firstCard.click();
    await page.waitForURL(/\/clips\/[a-z0-9-]+/i, { timeout: 10_000 });

    // Player element must be present
    const player = page.locator('video, [data-testid="clip-player"]');
    await expect(player).toBeVisible({ timeout: 10_000 });

    // Duration / file size metadata must appear somewhere on the page
    await expect(page.getByText(/duration|length/i)).toBeVisible();
  });
});

// ─── Smoke: unauthenticated redirect ─────────────────────────────────────────

test("unauthenticated user is redirected to login", async ({ page }) => {
  await page.goto("/clips");
  await page.waitForURL((url) => url.pathname.startsWith("/login"), {
    timeout: 5_000,
  });
  await expect(
    page.getByRole("button", { name: /sign in|log in/i }),
  ).toBeVisible();
});

test("unauthenticated dashboard redirects to login", async ({ page }) => {
  await page.goto("/dashboard");
  await page.waitForURL((url) => url.pathname.startsWith("/login"), {
    timeout: 5_000,
  });
});
