/**
 * Automated mobile screenshot capture for the README.
 *
 * Usage:
 *   npx playwright test scripts/screenshots.ts
 *
 * Expects the server to be running at BASE_URL (default http://localhost:3000)
 * with a seeded user (username/password from env: SCREENSHOT_USER / SCREENSHOT_PASS).
 */
import { test, expect, type Page } from "@playwright/test";
import path from "path";

const BASE_URL = process.env.BASE_URL ?? "http://localhost:3000";
const USERNAME = process.env.SCREENSHOT_USER ?? "demo";
const PASSWORD = process.env.SCREENSHOT_PASS ?? "demo";

const OUT_DIR = path.resolve(__dirname, "..", "docs", "screenshots");

/** Log in and return an authenticated page. */
async function login(page: Page) {
  await page.goto(`${BASE_URL}/login`);
  await page.fill("#username", USERNAME);
  await page.fill("#password", PASSWORD);
  await page.click('button[type="submit"]');
  await page.waitForURL(`${BASE_URL}/`);
}

/** Take a viewport-sized screenshot (fixed 390x844). */
async function snap(page: Page, name: string) {
  // Wait for any HTMX swaps / animations to settle.
  await page.waitForTimeout(600);
  await page.screenshot({
    path: path.join(OUT_DIR, `${name}.png`),
  });
}

test.describe("README screenshots", () => {
  test.use({
    viewport: { width: 390, height: 844 }, // iPhone 14
    deviceScaleFactor: 3,
    isMobile: true,
    hasTouch: true,
  });

  test("capture all screens", async ({ page }) => {
    await login(page);

    // ── Launcher ──
    await snap(page, "launcher");

    // Edit mode: drag handles to reorder, eye toggles to hide.
    await page.locator(".launcher-edit-btn").click();
    await page.waitForSelector("[data-launcher-handle]");
    await snap(page, "launcher-edit");
    await page.locator(".launcher-done-btn").click();

    // ── LeanFin ──
    await page.goto(`${BASE_URL}/leanfin`);
    await snap(page, "leanfin-transactions");

    // Open an allocation editor and click "More details" to show the raw payload
    await page.locator(".label-add-btn").first().click();
    await page.waitForSelector(".alloc-editor");
    await page.locator("button", { hasText: /More details|Más detalles/ }).first().click();
    await page.waitForSelector(".json-viewer");
    await snap(page, "leanfin-transaction-details");

    await page.goto(`${BASE_URL}/leanfin/accounts`);
    await snap(page, "leanfin-accounts");

    await page.goto(`${BASE_URL}/leanfin/balance-evolution`);
    // Wait for chart to render.
    await page.waitForTimeout(1000);
    await snap(page, "leanfin-balance");

    await page.goto(`${BASE_URL}/leanfin/breakdown`);
    // Pick a group so both charts are visible in the screenshot.
    const pills = page.locator(".label-pill");
    await pills.nth(1).click();
    await page.waitForTimeout(1500);
    await snap(page, "leanfin-breakdown");

    await page.goto(`${BASE_URL}/leanfin/labels`);
    await snap(page, "leanfin-labels");

    await page.goto(`${BASE_URL}/leanfin/invest`);
    // Wait for the charts to render.
    await page.waitForTimeout(1500);
    await snap(page, "leanfin-invest");

    // ── MindFlow ──
    await page.goto(`${BASE_URL}/mindflow`);
    // Wait for D3 mind map to render.
    await page.waitForTimeout(1500);
    await snap(page, "mindflow-map");

    await page.goto(`${BASE_URL}/mindflow/inbox`);
    await snap(page, "mindflow-inbox");

    await page.goto(`${BASE_URL}/mindflow/actions`);
    await snap(page, "mindflow-actions");

    // ── VoiceToText ──
    await page.goto(`${BASE_URL}/voice`);
    await snap(page, "voice-to-text");

    // ── FormInput ──
    await page.goto(`${BASE_URL}/forms`);
    await snap(page, "form-input-inputs");

    // Open a fixed-row input so the spreadsheet view (with the global search
    // box, per-column sort buttons and the frozen row-identifier column) is
    // captured. Named explicitly rather than taken as the first row: the
    // seeded inputs share a created_at second, so list order is arbitrary.
    const openInput = async (name: string) => {
      await page.goto(`${BASE_URL}/forms`);
      await page.locator("table tbody tr td a", { hasText: name }).first().click();
      await page.waitForSelector(".ci-input-table");
    };

    await openInput("Week 10 quiz");
    await snap(page, "form-input-view");

    // A dynamic input, which additionally carries the row controls: a delete
    // button per row and the "+ Add row" strip under the grid. Both only
    // render when the input is not bound to a row set. The delete buttons are
    // hover-revealed on pointer devices but always shown on touch, which this
    // mobile viewport emulates.
    await openInput("March expenses");
    await snap(page, "form-input-row-editing");

    await page.goto(`${BASE_URL}/forms/row-sets`);
    await snap(page, "form-input-row-sets");

    await page.goto(`${BASE_URL}/forms/form-types`);
    await snap(page, "form-input-form-types");

    // CSV-upload tab on the new-input page. Pick a fixed-row form type so
    // the help hint shows the more informative "first column is the key" copy.
    await page.goto(`${BASE_URL}/forms/new`);
    await page.locator("#tab-btn-csv").click();
    await page.locator("#csv_form_type_id").selectOption({ label: "Weekly quiz" });
    await page.locator("#csv_input_name").fill("Week 12 quiz");
    await snap(page, "form-input-csv-upload");

    // ── FileClipboard ──
    // Seeding deliberately inserts no files (a demo row would have to point at
    // real bytes on disk), so upload a few through the UI to fill the list.
    await page.goto(`${BASE_URL}/file_clipboard`);
    const demoFiles: [string, string, number][] = [
      ["boarding-pass.pdf", "application/pdf", 240 * 1024],
      ["holiday-photos.zip", "application/zip", 4_200 * 1024],
      ["meeting-notes.md", "text/markdown", 2 * 1024],
    ];
    for (const [name, mimeType, size] of demoFiles) {
      await page.setInputFiles("#fc-file-input", {
        name,
        mimeType,
        buffer: Buffer.alloc(size, "x"),
      });
      // Uploads run one at a time; wait for the row to land in the list.
      await page.waitForSelector(`text=${name}`, { timeout: 15000 });
    }
    await snap(page, "file-clipboard");

    // ── Challenges ──
    // Seeding inserts a few sample problems when no dataset is imported, and
    // marks three of them, so both the problem and the stats have content.
    await page.goto(`${BASE_URL}/challenges`);
    await snap(page, "challenges-picker");

    await page.locator("a.challenges-start").first().click();
    await page.waitForURL(/\/challenges\/practice\/[a-z-]+$/);
    await page.locator(".challenges-reveal > summary").click();
    // KaTeX typesets client-side; .katex only exists if the script ran.
    await expect(page.locator(".challenges-problem .katex").first()).toBeVisible();
    await snap(page, "challenges-problem");

    // The seed's wrong answer is still cooling off; "Now" makes it due, so
    // the landing shows a Start button and the tab its badge.
    await page.goto(`${BASE_URL}/challenges/review`);
    await page.locator('.challenges-review-delay button[value="0"]').click();
    await expect(page.locator("#challenges-review-badge")).toBeVisible();
    await snap(page, "challenges-review");

    await page.goto(`${BASE_URL}/challenges/stats`);
    await snap(page, "challenges-stats");

    // ── Notes ──
    await page.goto(`${BASE_URL}/notes`);
    await snap(page, "notes-list");

    // Open the first note for editing. The editor is now Tiptap+Yjs and
    // mounts client-side into an empty #notes-editor, so we wait for the
    // .ProseMirror class Tiptap adds and type demo content into it before
    // capturing — otherwise the screenshot would be an empty box.
    const firstNote = page.locator('a[href^="/notes/"]').first();
    if (await firstNote.isVisible()) {
      await firstNote.click();
      await page.waitForSelector(".ProseMirror", { timeout: 8000 });
      await page.click(".ProseMirror");
      await page.keyboard.type(
        "# Project Kickoff\n## Attendees\nAlice, Bob, Carol\n## Notes\nShip early, iterate fast.",
      );
      await page.waitForTimeout(500);
      await snap(page, "notes-editor");
    }
  });
});
