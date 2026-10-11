/**
 * E2E helpers shared across test files.
 *
 * AUTH STRATEGY
 * The tests use Supabase magic-link auth. In CI/staging, set:
 *   E2E_TEST_EMAIL    — email of a seeded test account
 *   E2E_TEST_PASSWORD — password for that account
 * When running locally against the dev server these default to the
 * development seed values defined in supabase/seed.sql.
 */

import { type Page } from "@playwright/test";

export const TEST_EMAIL = process.env.E2E_TEST_EMAIL ?? "e2e@clippingtool.test";
export const TEST_PASSWORD =
  process.env.E2E_TEST_PASSWORD ?? "TestPassword123!";

/** Sign in via the login form and wait for the dashboard to load. */
export async function signIn(page: Page): Promise<void> {
  await page.goto("/login");
  await page.getByLabel(/email/i).fill(TEST_EMAIL);
  await page.getByLabel(/password/i).fill(TEST_PASSWORD);
  await page.getByRole("button", { name: /sign in|log in/i }).click();
  // Wait for a redirect away from /login — confirms auth succeeded.
  await page.waitForURL((url) => !url.pathname.startsWith("/login"), {
    timeout: 10_000,
  });
}

/** Wait for a clip card whose title matches `name` to reach "ready" state. */
export async function waitForClipReady(
  page: Page,
  name: string,
  timeout = 60_000,
): Promise<void> {
  // Poll: the clip card shows a "ready" or "complete" badge.
  await page.waitForFunction(
    (n) => {
      const cards = Array.from(
        document.querySelectorAll('[data-testid="clip-card"]'),
      );
      const card = cards.find((el) => el.textContent?.includes(n));
      return (
        card !== undefined && /ready|complete/i.test(card.textContent ?? "")
      );
    },
    name,
    { timeout },
  );
}
