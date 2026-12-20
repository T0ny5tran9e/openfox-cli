// allow: SIZE_OK — one cross-browser spec file sharing the fixture opener; splitting would duplicate the zero-network harness per file
import { expect, test } from "playwright/test";
import type { Page } from "playwright/test";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

// Todo 18: cross-browser suite for spec sections 18.4 (renderer) and the
// Todo 16 keyboard scheme / Todo 17 feedback capture flow. Runs headless
// on Chromium, Firefox, and WebKit against the single generated artifact.

const fixtureUrl: string = pathToFileURL(
  join(process.cwd(), "tests/browser/fixtures/review.html"),
).href;

const expectedBrowserVersions: Readonly<Record<string, string>> = {
  chromium: "160.0.8195.19",
  firefox: "162.0",
  webkit: "27.2",
};

interface OpenedFixture {
  readonly externalRequests: readonly string[];
  readonly consoleErrors: readonly string[];
}

async function openFixture(page: Page): Promise<OpenedFixture> {
  const externalRequests: string[] = [];
  const consoleErrors: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "error") {
      consoleErrors.push(message.text());
    }
  });
  page.on("pageerror", (error: Error) => {
    consoleErrors.push(error.message);
  });
  // Zero-network assertion harness: every non-file/data/blob request is
  // aborted and recorded; tests assert the recorded list stays empty.
  await page.route("**/*", async (route) => {
    const url: string = route.request().url();
    if (
      url.startsWith("file:") ||
      url.startsWith("data:") ||
      url.startsWith("blob:")
    ) {
      await route.continue();
    } else {
      externalRequests.push(url);
      await route.abort();
    }
  });
  await page.goto(fixtureUrl);
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );
  return { externalRequests, consoleErrors };
}

test("records the actual browser engine version", async ({ browser }, testInfo) => {
  const projectName: string = testInfo.project.name;
  const expected: string | undefined = expectedBrowserVersions[projectName];
  expect(expected, `pinned version for project ${projectName}`).toBeDefined();
  expect(browser.version()).toBe(expected);
});

test("loads as one offline file with chapters, findings, and diff", async ({
  page,
}) => {
  const { externalRequests, consoleErrors } = await openFixture(page);

  const reviewId: unknown = await page.evaluate(() =>
    Reflect.get(window, "__openfoxReview"),
  );
  expect(reviewId).toMatchObject({ review_id: "review_browser1" });

  await expect(page.locator("section.chapter")).toHaveCount(2);
  await expect(page.locator("#chapter-chapter_1")).toContainText(
    "Data model changes",
  );
  await expect(page.locator("#chapter-chapter_2")).toContainText("Call sites");
  await expect(page.locator(".finding")).toHaveCount(4);
  await expect(page.locator("#finding-finding_1")).toContainText(
    "src/model.rs:2-2",
  );

  // Diff sections render, including rename and binary-file handling.
  await expect(page.locator("#diff-viewer")).toBeVisible();
  await expect(page.locator("#file-src-model-rs")).toContainText(
    "src/old_model.rs \u2192 src/model.rs",
  );
  await expect(page.locator("#file-assets-logo-png")).toContainText(
    "Binary file",
  );
  await expect(page.locator("#diff-line-src-model-rs-new-2")).toContainText(
    "new_code();",
  );

  await expect(page.locator("html")).toHaveAttribute("data-quality", "full");
  const prologue = page.locator("#summary.prologue-section");
  await expect(prologue).toBeVisible();
  await expect(prologue.locator(".prologue-why h3")).toHaveText(
    "Why this change?",
  );
  await expect(prologue.locator(".prologue-motivation")).toContainText(
    "single entry point for state transitions",
  );
  await expect(prologue.locator(".prologue-root-cause")).toContainText(
    "bypassing validation",
  );
  await expect(prologue.locator(".prologue-what h3")).toHaveText(
    "What it does",
  );
  await expect(prologue.locator(".prologue-outcome")).toContainText(
    "What changed and why",
  );
  await expect(prologue.locator(".prologue-key-changes h3")).toHaveText(
    "Key Changes",
  );
  await expect(prologue.locator(".prologue-key-change")).toHaveCount(2);
  await expect(prologue.locator(".prologue-key-change-summary").first()).toHaveText(
    "Guarded transitions",
  );
  await expect(prologue.locator(".review-focus h3")).toHaveText(
    "Review Focus",
  );
  await expect(prologue.locator(".focus-area")).toHaveCount(1);
  await expect(prologue.locator(".focus-area.severity-critical")).toContainText(
    "State transition guard",
  );
  await expect(prologue.locator(".focus-location")).toHaveText("model.rs");
  await expect(prologue.locator(".mermaid-source")).toContainText(
    "flowchart LR",
  );
  await expect(prologue.locator(".complexity-pill.complexity-medium")).toContainText(
    "medium",
  );

  const chapter1 = page.locator("#chapter-chapter_1");
  await expect(chapter1.locator(".risk-pill.risk-medium")).toHaveText(
    "Risk: Medium",
  );
  await expect(chapter1.locator(".risk-pill")).toHaveAttribute(
    "data-risk",
    "medium",
  );
  await expect(chapter1.locator(".risk-reasons li")).toHaveCount(2);
  await expect(chapter1.locator(".risk-reasons")).toContainText(
    "core state model",
  );
  await expect(
    page.locator("#chapter-chapter_2 .risk-pill.risk-low"),
  ).toHaveText("Risk: Low");
  await expect(
    page.locator("#chapter-chapter_2 .risk-reasons li"),
  ).toHaveCount(1);
  await expect(chapter1.locator(".what-to-review h3")).toHaveText(
    "What to Review",
  );
  await expect(chapter1.locator("a.key-change-link")).toHaveAttribute(
    "href",
    "#hunk-src-model-rs-1",
  );
  await expect(chapter1.locator("a.key-change-link")).toContainText(
    "Did the guard reject invalid transitions?",
  );
  await expect(chapter1.locator(".checked-clear")).toContainText(
    "Checked clear:",
  );
  const chapter2Files = page.locator(
    "#chapter-chapter_2 .files-tree .file-group",
  );
  await expect(chapter2Files).toHaveCount(1);
  await expect(chapter2Files.locator(".file-dir-label")).toHaveText("src");
  await expect(chapter2Files.locator(".file-basename")).toHaveCount(2);
  await expect(page.locator("#files .file-entry")).toHaveCount(3);

  const diffData: unknown = await page.evaluate(() => {
    const block = document.querySelector("#diff-data");
    return block === null
      ? null
      : (JSON.parse(block.textContent ?? "{}") as { files?: unknown[] }).files
          ?.length;
  });
  expect(diffData).toBe(3);
  await expect(page.locator("body")).not.toContainText(
    "No diff data embedded",
  );

  // Explicit zero-network assertion (spec 18.4 offline artifact).
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

test("What-to-Review checklist link jumps to its hunk", async ({ page }) => {
  await openFixture(page);
  const link = page.locator(
    '#chapter-chapter_1 a.key-change-link[href="#hunk-src-model-rs-1"]',
  );
  await link.click();
  expect(new URL(page.url()).hash).toBe("#hunk-src-model-rs-1");
  await expect(page.locator("#hunk-src-model-rs-1")).toBeVisible();
  await expect(page.locator("#hunk-src-model-rs-1 .diff-hunk-header")).toContainText(
    "@@ -1,3 +1,3 @@",
  );

  const box = page.locator(
    '#chapter-chapter_1 .keychange-viewed-checkbox[data-viewed-id="keychange:chapter_1:0"]',
  );
  await box.check();
  await expect(box).toBeChecked();
});

test("chapter navigation jumps to the chapter section", async ({ page }) => {
  await openFixture(page);
  await page.locator('#chapter-nav a[href="#chapter-chapter_2"]').click();
  await expect(page.locator("#chapter-chapter_2")).toBeVisible();
  expect(new URL(page.url()).hash).toBe("#chapter-chapter_2");
});

test("severity filters toggle by keyboard with counts and status", async ({
  page,
}) => {
  await openFixture(page);
  const warning = page.locator('[data-severity-filter="warning"]');
  await warning.focus();
  await expect(warning).toBeFocused();
  await page.keyboard.press("Space");

  await expect(page.locator("#finding-finding_2")).toBeHidden();
  await expect(page.locator("#finding-finding_4")).toBeHidden();
  await expect(page.locator("#finding-finding_1")).toBeVisible();
  await expect(page.locator("#finding-finding_3")).toBeVisible();
  await expect(page.locator("#filter-status")).toHaveText(
    "Showing 2 of 4 findings.",
  );
  await expect(page.locator('[data-severity-count="warning"]')).toHaveText(
    "0",
  );

  await page.locator("#filter-reset").click();
  await expect(page.locator(".finding:visible")).toHaveCount(4);
  await expect(page.locator("#filter-status")).toHaveText(
    "Showing 4 of 4 findings.",
  );
});

test("Tab reaches skip link, nav, filters, then finding cards", async ({
  page,
}) => {
  await openFixture(page);
  await page.keyboard.press("Tab");
  await expect(page.locator(".skip-link")).toBeFocused();

  // Bounded Tab walk (Todo 16 scheme) until the first finding card holds
  // focus; every step is a real focus change, never a timed wait.
  let focused = false;
  for (let step = 0; step < 40 && !focused; step += 1) {
    await page.keyboard.press("Tab");
    focused = await page.evaluate(
      () => document.activeElement?.id === "finding-finding_1",
    );
  }
  expect(focused).toBe(true);
  await expect(page.locator("#finding-finding_1")).toBeFocused();
});

test("keyboard opens detail, arrows move, Escape closes and refocuses", async ({
  page,
}) => {
  await openFixture(page);
  const firstCard = page.locator("#finding-finding_1");
  await firstCard.focus();
  // Focus alone populates the panel without moving focus (Todo 16).
  await expect(page.locator("#finding-detail")).toBeVisible();
  await expect(page.locator("#finding-detail-title")).toHaveText(
    "Critical issue",
  );
  await expect(firstCard).toBeFocused();

  await page.keyboard.press("ArrowDown");
  await expect(page.locator("#finding-finding_2")).toBeFocused();
  await expect(page.locator("#finding-detail-title")).toHaveText(
    "Unchecked boundary",
  );
  await page.keyboard.press("ArrowUp");
  await expect(firstCard).toBeFocused();

  // Enter on the card moves focus into the panel.
  await page.keyboard.press("Enter");
  await expect(page.locator("#finding-detail-title")).toBeFocused();

  // Escape closes and returns focus to the Details button without the
  // panel reopening (Todo 16 focusin regression).
  await page.keyboard.press("Escape");
  await expect(page.locator("#finding-detail")).toBeHidden();
  await expect(
    page.locator('.finding-select[data-finding-id="finding_1"]'),
  ).toBeFocused();
  await expect(page.locator("#finding-detail")).toBeHidden();
});

test("detail panel shows location and source jump highlights the diff", async ({
  page,
}) => {
  await openFixture(page);
  await page
    .locator('.finding-select[data-finding-id="finding_1"]')
    .click();
  await expect(page.locator("#finding-detail")).toBeVisible();
  await expect(page.locator("#finding-detail-title")).toHaveText(
    "Critical issue",
  );
  await expect(page.locator("#finding-detail-location")).toHaveText(
    "src/model.rs:2-2 (RIGHT)",
  );

  await page.locator("#finding-detail-source").click();
  await expect(page.locator("#diff-line-src-model-rs-new-2")).toHaveClass(
    /is-highlighted/,
  );
  await expect(page.locator(".diff-line.is-highlighted")).toHaveCount(1);
  expect(new URL(page.url()).hash).toBe("#file-src-model-rs");
});

test("malicious finding payloads stay inert text", async ({ page }) => {
  const { externalRequests, consoleErrors } = await openFixture(page);

  await expect(page.locator("#finding-finding_4 .finding-body")).toContainText(
    "window.__pwned=1",
  );
  await expect(page.locator("#finding-finding_4")).toContainText(
    "javascript:alert(3)",
  );

  // Open the detail panel: the payload must render as text only.
  await page
    .locator('.finding-select[data-finding-id="finding_4"]')
    .click();
  await expect(page.locator("#finding-detail-text")).toContainText(
    "</script><script>window.__pwned=1</script>",
  );

  const pwned: unknown = await page.evaluate(() =>
    Reflect.get(window, "__pwned"),
  );
  expect(pwned).toBeUndefined();
  expect(page.url()).toBe(fixtureUrl);

  // Exactly the four emitted script blocks exist; nothing was injected.
  const scriptCount: unknown = await page.evaluate(
    () => document.scripts.length,
  );
  expect(scriptCount).toBe(4);
  await expect(page.locator('a[href^="javascript:"]')).toHaveCount(0);
  await expect(page.locator("img[onerror]")).toHaveCount(0);
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

interface ExportedEntry {
  readonly kind: string;
  readonly body: string;
  readonly target: {
    readonly file_path: string;
    readonly finding_id?: string;
    readonly start_line: number;
    readonly end_line: number;
  };
}

interface ExportedFeedback {
  readonly schema_version: string;
  readonly review_id: string;
  readonly head_sha: string;
  readonly feedback: readonly ExportedEntry[];
}

test("feedback note captures, bans markup, and exports JSON", async ({
  page,
}) => {
  await openFixture(page);
  await expect(page.locator("#feedback-unsubmitted-banner")).toBeHidden();

  // Clicking the finding card opens the Todo 17 finding-note form.
  await page.locator("#finding-finding_1 .finding-title").click();
  const note = page.locator("#feedback-finding-note");
  await expect(note).toBeVisible();
  const noteText = "Check <img src=x onerror=window.__pwned=1> path";
  await note.fill(noteText);
  await page
    .locator('#feedback-active-form button[type="submit"]')
    .click();

  await expect(page.locator("#feedback-unsubmitted-banner")).toBeVisible();
  await expect(page.locator("#feedback-list")).toContainText(noteText);
  await expect(page.locator("#feedback-list img")).toHaveCount(0);
  const pwnedBeforeExport: unknown = await page.evaluate(() =>
    Reflect.get(window, "__pwned"),
  );
  expect(pwnedBeforeExport).toBeUndefined();

  const downloadName: Promise<string | null> = page
    .waitForEvent("download")
    .then((download) => download.suggestedFilename())
    .catch(() => null);
  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const filename: string | null = await downloadName;
  if (filename !== null) {
    expect(filename).toBe("feedback.json");
  }

  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.schema_version).toBe("1");
  expect(exported.review_id).toBe("review_browser1");
  expect(exported.head_sha).toBe("2222222222222222222222222222222222222222");
  expect(exported.feedback).toHaveLength(1);
  const entry: ExportedEntry | undefined = exported.feedback[0];
  expect(entry?.kind).toBe("finding_comment");
  expect(entry?.body).toBe(noteText);
  expect(entry?.target.file_path).toBe("src/model.rs");
  expect(entry?.target.finding_id).toBe("finding_1");
  expect(entry?.target.start_line).toBe(2);
  expect(entry?.target.end_line).toBe(2);

  await expect(page.locator("#feedback-unsubmitted-banner")).toBeHidden();
  await expect(page.locator("#feedback-list .feedback-submitted")).toHaveCount(
    1,
  );
});

test("viewed state persists across reload, reset clears it, and next-unreviewed focuses first unchecked", async ({
  page,
}) => {
  await openFixture(page);
  const chapterBox = page.locator('[data-viewed-id="chapter:chapter_1"]');
  const fileBox = page.locator(
    '#chapter-chapter_1 [data-viewed-id="file:src/model.rs"]',
  );
  await chapterBox.check();
  await fileBox.check();
  await expect(page.locator("#review-progress")).toHaveText(
    "1/2 chapters \u00b7 1/3 files",
  );

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );
  await expect(chapterBox).toBeChecked();
  await expect(fileBox).toBeChecked();
  await expect(page.locator("#review-progress")).toHaveText(
    "1/2 chapters \u00b7 1/3 files",
  );

  await page.locator("#reset-viewed").click();
  await expect(chapterBox).not.toBeChecked();
  await expect(fileBox).not.toBeChecked();
  await expect(page.locator("#review-progress")).toHaveText(
    "0/2 chapters \u00b7 0/3 files",
  );

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );
  await expect(chapterBox).not.toBeChecked();
  await expect(fileBox).not.toBeChecked();

  await page.locator("#next-unreviewed").click();
  await expect(chapterBox).toBeFocused();
});

test("crafted hash fingerprint beats seeded localStorage", async ({ page }) => {
  await openFixture(page);
  const crafted: string = await page.evaluate(() => {
    const boxes = Array.from(document.querySelectorAll("[data-viewed-id]"));
    const bytes: number[] = [0];
    boxes.forEach((box, index) => {
      if (box.getAttribute("data-viewed-id") === "file:src/lib.rs") {
        const slot = Math.floor(index / 8);
        while (bytes.length <= slot) {
          bytes.push(0);
        }
        bytes[slot] = (bytes[slot] ?? 0) | (1 << (index % 8));
      }
    });
    let binary = "";
    bytes.forEach((byte) => {
      binary += String.fromCharCode(byte);
    });
    const encoded = btoa(binary)
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
    const review = Reflect.get(window, "__openfoxReview") as {
      review_id?: string;
    };
    const prefix = String(review?.review_id ?? "").slice(0, 8);
    return prefix + "." + encoded;
  });
  await page.addInitScript(() => {
    if (!window.location.hash.includes("s=")) {
      return;
    }
    try {
      window.localStorage.setItem(
        "openfox.v2.review_browser1",
        JSON.stringify(["chapter:chapter_2"]),
      );
    } catch {
      // Storage tier unavailable on this file origin; hash must still win.
    }
  });
  await page.goto(fixtureUrl + "?viewed=hash#s=" + crafted);
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );
  await expect(
    page.locator('[data-viewed-id="file:src/lib.rs"]'),
  ).toBeChecked();
  await expect(
    page.locator('[data-viewed-id="chapter:chapter_2"]'),
  ).not.toBeChecked();
  await expect(page.locator("#review-progress")).toHaveText(
    "0/2 chapters \u00b7 1/3 files",
  );
});
