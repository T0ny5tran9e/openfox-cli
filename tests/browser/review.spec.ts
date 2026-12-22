// allow: SIZE_OK — one cross-browser spec file sharing the fixture opener; splitting would duplicate the zero-network harness per file
import { expect, test } from "playwright/test";
import type { Page } from "playwright/test";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

// Cross-browser suite against the canonical stage-UI renderer: the
// template asset renders into <main id="app"> from the single #run-data
// JSON block (routes overview/segments/files/raw-diff/data as run-nav
// sections under the stage header), sets html[data-review-ready] when
// render completes, and
// exposes window.__openfoxRender for JSON swaps. Marks (segment/file)
// are ephemeral in this template; key-change checks and per-line
// comments persist in localStorage. The OpenFox feedback panel
// (feedback.js) stays appended after a shim copying __ofxData.ir to
// window.__openfoxReview.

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

async function openFixture(
  page: Page,
  url: string = fixtureUrl,
): Promise<OpenedFixture> {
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
  await page.goto(url);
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

test("loads as one offline file with segments, findings, and diff", async ({
  page,
}) => {
  const { externalRequests, consoleErrors } = await openFixture(page);

  const tplData: unknown = await page.evaluate(() =>
    Reflect.get(window, "__ofxData"),
  );
  expect(tplData).toMatchObject({
    run: { id: "review_browser1", repoName: "project" },
    ir: { review_id: "review_browser1", quality: { status: "full" } },
  });
  const totals: unknown = await page.evaluate(() => {
    const data = Reflect.get(window, "__ofxData") as {
      run?: { totals?: unknown };
    };
    return data?.run?.totals;
  });
  expect(totals).toMatchObject({ additions: 2, deletions: 1, files: 3, segments: 2 });

  // The feedback shim mirrors the raw IR for feedback.js.
  const shimReview: unknown = await page.evaluate(() =>
    Reflect.get(window, "__openfoxReview"),
  );
  expect(shimReview).toMatchObject({ review_id: "review_browser1" });

  // Stage chrome: brand header with the openfox logo + theme toggle,
  // run-nav pills (Chapters 2 / Files changed 3), run id block.
  await expect(page.locator("header #ofx-logo")).toBeVisible();
  await expect(page.locator("header:has(#ofx-logo)")).toContainText("OpenFox");
  await expect(page.locator("#theme-toggle")).toBeVisible();
  await expect(page.locator('#overview [data-nav="overview"]')).toContainText(
    "Chapters",
  );
  await expect(page.locator('#overview [data-nav="overview"]')).toContainText(
    "2",
  );
  await expect(page.locator('#overview [data-nav="files"]')).toContainText(
    "Files changed",
  );
  await expect(page.locator('#overview [data-nav="files"]')).toContainText(
    "3",
  );
  await expect(page.locator("#overview")).toContainText("review_browser1");

  // Overview route is the default visible section.
  await expect(page.locator("#overview")).toBeVisible();
  const prologue = page.locator("#ofx-prologue-card");
  await expect(prologue).toContainText("Why this change?");
  await expect(prologue).toContainText(
    "single entry point for state transitions",
  );
  await expect(prologue).toContainText("Root cause");
  await expect(prologue).toContainText("bypassing validation");
  await expect(prologue).toContainText("What it does");
  await expect(prologue).toContainText("What changed and why");
  await expect(prologue).toContainText("medium");
  await expect(prologue).toContainText("Two call sites updated");
  await expect(prologue.locator(".ofx-mermaid svg")).toBeVisible();
  await expect(prologue.locator(".kc-mini li")).toHaveCount(2);
  await expect(prologue.locator(".kc-mini li").first()).toContainText(
    "Guarded transitions",
  );
  await expect(prologue.locator(".focus-list li")).toHaveCount(2);
  await expect(prologue.locator(".focus-list li").first()).toContainText(
    "State transition guard",
  );
  await expect(prologue.locator(".focus-list li").last()).toBeVisible();
  await expect(prologue.locator(".focus-list li").last()).toContainText(
    "Coverage note",
  );
  await expect(prologue.locator(".focus-list .floc").first()).toHaveText(
    "model.rs",
  );

  await expect(page.locator(".chlist .chrow")).toHaveCount(2);
  await expect(page.locator(".chlist .chrow").first()).toContainText(
    "Data model changes",
  );
  await expect(page.locator(".chlist .chrow").first()).toContainText(
    "Medium risk",
  );

  await expect(page.locator("#overview .finding")).toHaveCount(4);
  await expect(page.locator("#finding-finding_1 .floc")).toHaveText(
    "src/model.rs:2",
  );
  await expect(page.locator("#finding-finding_1")).toContainText(
    "Invalid state transition corrupts the model.",
  );
  await expect(page.locator("#finding-finding_1 .fev")).toHaveText(
    "src/model.rs:2",
  );
  await expect(page.locator("#finding-finding_4 .fev")).toContainText(
    "<img src=x onerror=window.__pwned=1>",
  );

  // Segment sections (hidden until routed; text assertions still apply).
  await expect(page.locator("#segment-1 .chtitle")).toHaveText(
    "Data model changes",
  );
  await expect(
    page.locator("#segment-1 .chmeta-row .riskchip").first(),
  ).toHaveText("Medium risk");
  await expect(page.locator("#segment-1 .risktip li")).toHaveCount(2);
  await expect(page.locator("#segment-1 .risktip li").first()).toContainText(
    "core state model",
  );
  await expect(
    page.locator("#segment-2 .chmeta-row .riskchip").first(),
  ).toHaveText("Low risk");
  await expect(page.locator("#segment-2 .risktip li")).toHaveCount(1);
  await expect(page.locator("#segment-1 .ofx-kc-text")).toContainText(
    "Did the guard reject invalid transitions?",
  );
  await expect(page.locator("#segment-1 .chscroll")).toContainText(
    "Introduces the new model",
  );
  await expect(page.locator("#segment-1 .filerow")).toHaveCount(1);
  await expect(page.locator("#segment-2 .filerow")).toHaveCount(1);
  await expect(page.locator("#segment-2 .fname")).toHaveText("main.rs");
  await expect(page.locator("#files .filerow")).toHaveCount(3);

  // Diff bodies render from generated renderedHtml (split data-diff).
  const modelBlock = page.locator(
    '#segment-1 .ofx-fileblock[data-filepath="src/model.rs"]',
  );
  await expect(modelBlock.locator("pre[data-diff]")).toHaveCount(1);
  await expect(
    modelBlock.locator('[data-line="2"][data-line-type^="change-addition"]'),
  ).toContainText("new_code();");
  await expect(
    modelBlock.locator('[data-line="2"][data-line-type^="change-deletion"]'),
  ).toContainText("old_code();");
  const binaryBlock = page.locator(
    '#files .ofx-fileblock[data-filepath="assets/logo.png"]',
  );
  await expect(binaryBlock).toContainText("assets/logo.png");
  await expect(binaryBlock.locator("pre[data-diff]")).toHaveCount(0);

  // Raw diff route lists every patch.
  await expect(page.locator("#raw-diff details")).toHaveCount(3);
  await expect(page.locator("#raw-diff")).toContainText("src/model.rs");
  await expect(page.locator("#raw-diff")).toContainText("new_code();");

  const runDataFiles: unknown = await page.evaluate(() => {
    const block = document.querySelector("#run-data");
    return block === null
      ? null
      : (JSON.parse(block.textContent ?? "{}") as { files?: unknown[] }).files
          ?.length;
  });
  expect(runDataFiles).toBe(3);

  // Explicit zero-network assertion (offline single-file artifact).
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

test("Reviewer checklist card highlights its diff rows and its checkbox checks", async ({ page }) => {
  await openFixture(page);
  await page.goto(fixtureUrl + "#segment-1");
  await expect(page.locator("#segment-1")).toBeVisible();

  const box = page.locator("#segment-1 .ofx-check").first();
  await box.click();
  await expect(box).toHaveAttribute("aria-checked", "true");
  await expect(page.locator("#segment-1 .ofx-kc-text").first()).toHaveClass(
    /ofx-kc-done/,
  );
  await expect(
    page.locator('#segment-1 .ofx-kc-badge[data-kc="1:0"]'),
  ).toHaveCount(1);

  const card = page.locator("#segment-1 .ofx-kc-card").first();
  await card.click();
  await expect(card).toHaveAttribute("aria-pressed", "true");
  const highlighted = page.locator(
    '#segment-1 .ofx-fileblock[data-filepath="src/model.rs"] [data-line="2"].ofx-kc-focused',
  );
  await expect(highlighted.first()).toContainText("new_code();");
});

test("segment row and run nav jump to their sections", async ({ page }) => {
  await openFixture(page);
  await page.locator(".chlist .chrow").nth(1).click();
  await expect(page.locator("#segment-2")).toBeVisible();
  expect(new URL(page.url()).hash).toBe("#segment-2");

  await page.locator('#segment-2 [data-nav="files"]').click();
  await expect(page.locator("#files")).toBeVisible();
  expect(new URL(page.url()).hash).toBe("#files");
});

test("findings render severity markers with per-severity counts", async ({
  page,
}) => {
  await openFixture(page);
  const severities: unknown = await page.evaluate(() =>
    Array.from(document.querySelectorAll("#overview .finding .sev")).map(
      (node) => node.getAttribute("class"),
    ),
  );
  expect(severities).toEqual([
    "sev critical",
    "sev warning",
    "sev info",
    "sev warning",
  ]);
  await expect(page.locator("#finding-finding_1")).toHaveAttribute(
    "data-severity",
    "critical",
  );
  await expect(page.locator("#finding-finding_1")).toHaveAttribute(
    "data-finding-id",
    "finding_1",
  );
  const counts: unknown = await page.evaluate(() => {
    const out: Record<string, number> = {};
    document.querySelectorAll("#overview .finding").forEach((node) => {
      const severity = node.getAttribute("data-severity") ?? "";
      out[severity] = (out[severity] ?? 0) + 1;
    });
    return out;
  });
  expect(counts).toEqual({ critical: 1, warning: 2, info: 1 });
});

test("number keys jump routes and ? opens the help dialog", async ({
  page,
}) => {
  await openFixture(page);
  // Routes: overview(1), segment-1(2), segment-2(3), files(4), ...
  await page.keyboard.press("3");
  await expect(page.locator("#segment-2")).toBeVisible();
  expect(new URL(page.url()).hash).toBe("#segment-2");

  await page.keyboard.press("?");
  await expect(page.locator("#help-dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator("#help-dialog")).toBeHidden();

  await page.keyboard.press("4");
  await expect(page.locator("#files")).toBeVisible();
  expect(new URL(page.url()).hash).toBe("#files");
});

test("malicious finding payloads stay inert text", async ({ page }) => {
  const { externalRequests, consoleErrors } = await openFixture(page);

  // The template's escape-first md() renders the payload as text; the
  // javascript: scheme is never linkified (https only). Either way it
  // stays text.
  await expect(page.locator("#finding-finding_4 .fdesc")).toContainText(
    "window.__pwned=1",
  );
  await expect(page.locator("#finding-finding_4")).toContainText(
    "javascript:alert(3)",
  );
  await expect(page.locator("#finding-finding_4")).toContainText(
    "<img src=x onerror=window.__pwned=1>",
  );

  const pwned: unknown = await page.evaluate(() =>
    Reflect.get(window, "__pwned"),
  );
  expect(pwned).toBeUndefined();
  expect(page.url()).toBe(fixtureUrl);

  // Exactly the four emitted script blocks exist (run-data, renderer,
  // shim, feedback); nothing was injected.
  const scriptCount: unknown = await page.evaluate(
    () => document.scripts.length,
  );
  expect(scriptCount).toBe(5);
  await expect(page.locator('a[href^="javascript:"]')).toHaveCount(0);
  await expect(page.locator("img[onerror]")).toHaveCount(0);
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

interface ExportedEntry {
  readonly id?: string;
  readonly kind: string;
  readonly body: string;
  readonly created_at?: string;
  readonly selected_text?: string;
  readonly anchor_path?: string;
  readonly element_selector?: string;
  readonly target: {
    readonly file_path: string;
    readonly finding_id?: string;
    readonly start_line: number;
    readonly end_line: number;
    readonly side?: string;
  };
}

interface ExportedFeedback {
  readonly schema_version: string;
  readonly review_id: string;
  readonly repository_id?: number;
  readonly pull_request_number?: number;
  readonly base_sha?: string;
  readonly head_sha: string;
  readonly feedback: readonly ExportedEntry[];
}

test("feedback note captures, bans markup, and exports JSON", async ({
  page,
}) => {
  await openFixture(page);
  await expect(page.locator("#feedback-draft-banner")).toBeHidden();
  await expect(page.locator("#feedback-draft-banner")).toHaveAttribute(
    "data-feedback-state",
    "exported",
  );

  // Clicking the finding card opens the finding-note form.
  await page.locator("#finding-finding_1").click();
  const note = page.locator("#feedback-finding-note");
  await expect(note).toBeVisible();
  const noteText = "Check <img src=x onerror=window.__pwned=1> path";
  await note.fill(noteText);
  await page
    .locator('#feedback-active-form button[type="submit"]')
    .click();

  await expect(page.locator("#feedback-draft-banner")).toBeVisible();
  await expect(page.locator("#feedback-draft-banner")).toHaveAttribute(
    "data-feedback-state",
    "draft",
  );
  await expect(page.locator("#feedback-list .feedback-draft")).toHaveCount(1);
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
  expect(exported.schema_version).toBe("2");
  expect(exported.review_id).toBe("review_browser1");
  expect(exported.repository_id).toBe(123);
  expect(exported.pull_request_number).toBe(42);
  expect(exported.base_sha).toBe("1111111111111111111111111111111111111111");
  expect(exported.head_sha).toBe("2222222222222222222222222222222222222222");
  expect(exported.feedback).toHaveLength(1);
  const entry: ExportedEntry | undefined = exported.feedback[0];
  expect(entry?.kind).toBe("finding_comment");
  expect(entry?.body).toBe(noteText);
  expect(entry?.target.file_path).toBe("src/model.rs");
  expect(entry?.target.finding_id).toBe("finding_1");
  expect(entry?.target.start_line).toBe(2);
  expect(entry?.target.end_line).toBe(2);
  expect(entry?.target.side).toBe("RIGHT");

  await expect(page.locator("#feedback-draft-banner")).toBeHidden();
  await expect(page.locator("#feedback-draft-banner")).toHaveAttribute(
    "data-feedback-state",
    "exported",
  );
  await expect(page.locator("#feedback-list .feedback-exported")).toHaveCount(
    1,
  );
  await expect(page.locator("#feedback-list .feedback-draft")).toHaveCount(0);
  await expect(
    page.locator(".feedback-submitted, .feedback-unsubmitted"),
  ).toHaveCount(0);
});

test("seeded ofx:notes local notes appear in the v2 export", async ({ page }) => {
  const { externalRequests, consoleErrors } = await openFixture(page);
  await page.evaluate(() => {
    window.localStorage.setItem(
      "ofx:notes:review_browser1",
      JSON.stringify([
        {
          id: "local-1700000000000",
          filePath: "src/model.rs",
          line: 2,
          side: "additions",
          body: "Seeded local note",
          author: "you",
          local: true,
        },
        {
          id: "local-1700000001000",
          filePath: "src/model.rs",
          line: 10,
          side: "deletions",
          body: "Seeded deletion note",
          author: "you",
          local: true,
        },
        {
          id: "db-99",
          filePath: "src/model.rs",
          line: 12,
          side: "additions",
          body: "Seed thread must be skipped",
          author: "reviewer",
          local: false,
          seed: true,
        },
        {
          id: "local-1700000002000",
          filePath: "src/model.rs",
          line: 2,
          side: "additions",
          body: "   ",
          author: "you",
          local: true,
        },
        "malformed",
      ]),
    );
  });

  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.schema_version).toBe("2");
  expect(exported.base_sha).toBe("1111111111111111111111111111111111111111");
  expect(exported.feedback).toHaveLength(2);

  const first: ExportedEntry | undefined = exported.feedback[0];
  const second: ExportedEntry | undefined = exported.feedback[1];
  expect(first?.kind).toBe("line_comment");
  expect(first?.body).toBe("Seeded local note");
  expect(first?.target).toEqual({
    file_path: "src/model.rs",
    start_line: 2,
    end_line: 2,
    side: "RIGHT",
  });
  expect(first?.created_at).toBe("2023-11-14T22:13:20.000Z");
  expect(first?.id).toBeDefined();
  expect(second?.kind).toBe("line_comment");
  expect(second?.body).toBe("Seeded deletion note");
  expect(second?.target).toEqual({
    file_path: "src/model.rs",
    start_line: 10,
    end_line: 10,
    side: "LEFT",
  });
  expect(second?.created_at).toBe("2023-11-14T22:13:21.000Z");
  expect(second?.id).toBeDefined();
  expect(second?.id).not.toBe(first?.id);

  const stored: unknown = await page.evaluate(() => {
    const storedRaw = window.localStorage.getItem("ofx:notes:review_browser1");
    return storedRaw === null ? null : (JSON.parse(storedRaw) as unknown);
  });
  expect(stored).toEqual([
    expect.objectContaining({
      body: "Seeded local note",
      feedbackId: first?.id,
    }),
    expect.objectContaining({
      body: "Seeded deletion note",
      feedbackId: second?.id,
    }),
    expect.objectContaining({ body: "Seed thread must be skipped" }),
    expect.objectContaining({ body: "   " }),
    "malformed",
  ]);

  await page.locator("#feedback-export").click();
  const rawAgain: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exportedAgain: ExportedFeedback = JSON.parse(rawAgain);
  expect(exportedAgain.feedback).toHaveLength(2);
  expect(exportedAgain.feedback.map((entry) => entry.id)).toEqual(
    exported.feedback.map((entry) => entry.id),
  );
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

test("theme note deleted in theme UI is pruned on re-export after reload", async ({
  page,
}) => {
  const { externalRequests, consoleErrors } = await openFixture(page);
  await page.evaluate(() => {
    window.localStorage.setItem(
      "ofx:notes:review_browser1",
      JSON.stringify([
        {
          id: "local-1700000000000",
          filePath: "src/model.rs",
          line: 2,
          side: "additions",
          body: "Theme note to delete",
          author: "you",
          local: true,
        },
      ]),
    );
  });

  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.feedback).toHaveLength(1);
  expect(exported.feedback[0]?.kind).toBe("line_comment");
  expect(exported.feedback[0]?.body).toBe("Theme note to delete");
  expect(exported.feedback[0]).not.toHaveProperty("themeNote");

  const drafts: unknown = await page.evaluate(() => {
    const draftsRaw = window.localStorage.getItem(
      "ofx:feedback-drafts:review_browser1",
    );
    return draftsRaw === null ? null : (JSON.parse(draftsRaw) as unknown);
  });
  expect(drafts).toEqual([
    expect.objectContaining({
      kind: "line_comment",
      body: "Theme note to delete",
      themeNote: true,
    }),
  ]);

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );

  // Simulate the theme UI deleting its thread: store rewritten without it.
  await page.evaluate(() => {
    window.localStorage.setItem("ofx:notes:review_browser1", JSON.stringify([]));
  });

  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const rawAgain: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exportedAgain: ExportedFeedback = JSON.parse(rawAgain);
  expect(
    exportedAgain.feedback.filter((entry) => entry.kind === "line_comment"),
  ).toHaveLength(0);
  expect(exportedAgain.feedback).toHaveLength(0);
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

test("theme note deleted and recreated exports one line_comment with new body", async ({
  page,
}) => {
  await openFixture(page);
  await page.evaluate(() => {
    window.localStorage.setItem(
      "ofx:notes:review_browser1",
      JSON.stringify([
        {
          id: "local-1700000000000",
          filePath: "src/model.rs",
          line: 2,
          side: "additions",
          body: "Original theme note",
          author: "you",
          local: true,
        },
      ]),
    );
  });

  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.feedback).toHaveLength(1);
  expect(exported.feedback[0]?.body).toBe("Original theme note");

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );

  // Simulate delete + recreate in the theme UI: new local id and body.
  await page.evaluate(() => {
    window.localStorage.setItem(
      "ofx:notes:review_browser1",
      JSON.stringify([
        {
          id: "local-1700000009000",
          filePath: "src/model.rs",
          line: 2,
          side: "additions",
          body: "Recreated theme note",
          author: "you",
          local: true,
        },
      ]),
    );
  });

  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const rawAgain: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exportedAgain: ExportedFeedback = JSON.parse(rawAgain);
  expect(exportedAgain.feedback).toHaveLength(1);
  const entry: ExportedEntry | undefined = exportedAgain.feedback[0];
  expect(entry?.kind).toBe("line_comment");
  expect(entry?.body).toBe("Recreated theme note");
  expect(entry?.target).toEqual({
    file_path: "src/model.rs",
    start_line: 2,
    end_line: 2,
    side: "RIGHT",
  });
  expect(
    exportedAgain.feedback.some((item) => item.body === "Original theme note"),
  ).toBe(false);
});

test("finding note without finding side exports no side key", async ({
  page,
}) => {
  await openFixture(page);
  await page.evaluate(() => {
    const review = Reflect.get(window, "__openfoxReview") as {
      findings?: readonly { id: string }[];
    };
    if (review && Array.isArray(review.findings)) {
      review.findings = review.findings.filter(
        (finding) => finding.id !== "finding_1",
      );
    }
  });

  await page.locator("#finding-finding_1").click();
  const note = page.locator("#feedback-finding-note");
  await expect(note).toBeVisible();
  await note.fill("Note without finding side");
  await page
    .locator('#feedback-active-form button[type="submit"]')
    .click();

  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.feedback).toHaveLength(1);
  const entry: ExportedEntry | undefined = exported.feedback[0];
  expect(entry?.kind).toBe("finding_comment");
  expect(entry?.body).toBe("Note without finding side");
  expect(entry?.target.finding_id).toBe("finding_1");
  expect(entry?.target).not.toHaveProperty("side");
});

test("text annotation exports structured selection fields, not body markers", async ({
  page,
}) => {
  await openFixture(page);
  await page.evaluate(() => {
    const node = document.querySelector("#finding-finding_1 .fdesc");
    if (!node) {
      throw new Error("finding description missing");
    }
    const range = document.createRange();
    range.selectNodeContents(node);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    document.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
  });
  const note = page.locator("#feedback-selection-note");
  await expect(note).toBeVisible();
  await note.fill("Text annotation note");
  await page
    .locator('#feedback-active-form button[type="submit"]')
    .click();
  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.schema_version).toBe("2");
  expect(exported.feedback).toHaveLength(1);
  const entry: ExportedEntry | undefined = exported.feedback[0];
  expect(entry?.kind).toBe("text_annotation");
  expect(entry?.body).toBe("Text annotation note");
  expect(entry?.selected_text).toContain("Invalid state transition");
  expect(entry?.anchor_path).toContain("(offsets ");
  expect(entry?.target.file_path).toBe("src/model.rs");
  expect(entry?.target.side).toBe("RIGHT");
});

test("element annotation exports structured element_selector, not a body marker", async ({
  page,
}) => {
  await openFixture(page);
  await page.locator("#feedback-element-toggle").click();
  await page.locator("#finding-finding_1 .floc").click();
  const note = page.locator("#feedback-element-note");
  await expect(note).toBeVisible();
  await note.fill("Element annotation note");
  await page
    .locator('#feedback-active-form button[type="submit"]')
    .click();
  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.schema_version).toBe("2");
  expect(exported.feedback).toHaveLength(1);
  const entry: ExportedEntry | undefined = exported.feedback[0];
  expect(entry?.kind).toBe("element_annotation");
  expect(entry?.body).toBe("Element annotation note");
  expect(entry?.element_selector).toContain("floc");
  expect(entry?.target.file_path).toBe("src/model.rs");
  expect(entry?.target.finding_id).toBe("finding_1");
  expect(entry?.target.side).toBe("RIGHT");
});

test("feedback drafts persist across reload and export once", async ({
  page,
}) => {
  const { externalRequests, consoleErrors } = await openFixture(page);
  await page.locator("#finding-finding_1").click();
  const note = page.locator("#feedback-finding-note");
  await expect(note).toBeVisible();
  await note.fill("Draft that survives reload");
  await page
    .locator('#feedback-active-form button[type="submit"]')
    .click();

  await expect(page.locator("#feedback-draft-banner")).toBeVisible();
  await expect(page.locator("#feedback-draft-banner")).toHaveAttribute(
    "data-feedback-state",
    "draft",
  );
  await expect(page.locator("#feedback-list .feedback-draft")).toHaveCount(1);
  await expect(page.locator("#feedback-list")).toContainText(
    "Draft that survives reload",
  );

  const storedBefore: unknown = await page.evaluate(() => {
    const raw = window.localStorage.getItem(
      "ofx:feedback-drafts:review_browser1",
    );
    return raw === null ? null : (JSON.parse(raw) as unknown);
  });
  expect(storedBefore).toEqual([
    expect.objectContaining({
      kind: "finding_comment",
      body: "Draft that survives reload",
      exported: false,
    }),
  ]);

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );

  await expect(page.locator("#feedback-draft-banner")).toBeVisible();
  await expect(page.locator("#feedback-draft-banner")).toHaveAttribute(
    "data-feedback-state",
    "draft",
  );
  await expect(page.locator("#feedback-list .feedback-draft")).toHaveCount(1);
  await expect(page.locator("#feedback-list .feedback-exported")).toHaveCount(
    0,
  );
  await expect(page.locator("#feedback-list")).toContainText(
    "Draft that survives reload",
  );

  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.feedback).toHaveLength(1);
  expect(exported.feedback[0]?.body).toBe("Draft that survives reload");

  await expect(page.locator("#feedback-draft-banner")).toBeHidden();
  await expect(page.locator("#feedback-draft-banner")).toHaveAttribute(
    "data-feedback-state",
    "exported",
  );
  await expect(page.locator("#feedback-list .feedback-exported")).toHaveCount(
    1,
  );
  await expect(
    page.locator(".feedback-submitted, .feedback-unsubmitted"),
  ).toHaveCount(0);

  await page.locator("#feedback-export").click();
  const rawAgain: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exportedAgain: ExportedFeedback = JSON.parse(rawAgain);
  expect(exportedAgain.feedback.map((entry) => entry.id)).toEqual(
    exported.feedback.map((entry) => entry.id),
  );
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

test("text annotation in a deletions cell exports side LEFT", async ({
  page,
}) => {
  await openFixture(page);
  await page.evaluate(() => {
    const host = document.createElement("div");
    host.setAttribute("data-deletions", "");
    host.setAttribute("data-file-path", "src/model.rs");
    host.textContent = "old_code();";
    document.body.appendChild(host);
    const range = document.createRange();
    range.selectNodeContents(host);
    const selection = window.getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    document.dispatchEvent(new MouseEvent("mouseup", { bubbles: true }));
  });
  const note = page.locator("#feedback-selection-note");
  await expect(note).toBeVisible();
  await note.fill("Deletion annotation note");
  await page
    .locator('#feedback-active-form button[type="submit"]')
    .click();
  await page.locator("#feedback-export").click();
  await expect(page.locator("#feedback-export-output")).toBeVisible();
  const raw: string = await page
    .locator("#feedback-export-output")
    .inputValue();
  const exported: ExportedFeedback = JSON.parse(raw);
  expect(exported.feedback).toHaveLength(1);
  const entry: ExportedEntry | undefined = exported.feedback[0];
  expect(entry?.kind).toBe("text_annotation");
  expect(entry?.body).toBe("Deletion annotation note");
  expect(entry?.target.side).toBe("LEFT");
  expect(entry?.target.file_path).toBe("src/model.rs");
  expect(entry?.target.finding_id).toBeUndefined();
  await expect(
    page.locator(".feedback-submitted, .feedback-unsubmitted"),
  ).toHaveCount(0);
});

test("key-change checks persist across reload while marks stay ephemeral", async ({
  page,
}) => {
  await openFixture(page);
  await page.goto(fixtureUrl + "#segment-1");
  await expect(page.locator("#segment-1")).toBeVisible();

  const box = page.locator("#segment-1 .ofx-check").first();
  await box.click();
  await expect(box).toHaveAttribute("aria-checked", "true");

  const segmentMark = page.locator(
    '#segment-1 .chbar .markbtn[aria-label="Mark segment as viewed"]',
  );
  await segmentMark.click();
  await expect(segmentMark).toHaveAttribute("aria-pressed", "true");
  const fileMark = page.locator(
    '#segment-1 .ofx-fileblock[data-filepath="src/model.rs"] .filehead .markbtn',
  );
  await fileMark.click();
  await expect(fileMark).toHaveAttribute("aria-pressed", "true");

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );
  await expect(page.locator("#segment-1")).toBeVisible();
  // Key-change checks persist in localStorage; viewed marks do not.
  await expect(box).toHaveAttribute("aria-checked", "true");
  await expect(segmentMark).toHaveAttribute("aria-pressed", "false");
  await expect(fileMark).toHaveAttribute("aria-pressed", "false");

  await box.click();
  await expect(box).toHaveAttribute("aria-checked", "false");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );
  await expect(box).toHaveAttribute("aria-checked", "false");
});

test("per-line comment editor posts a thread that persists across reload", async ({
  page,
}) => {
  await openFixture(page);
  await page.goto(fixtureUrl + "#segment-1");
  await expect(page.locator("#segment-1")).toBeVisible();

  const cell = page.locator(
    '#segment-1 .ofx-fileblock[data-filepath="src/model.rs"] [data-line="2"][data-line-type^="change-addition"]',
  );
  await cell.hover();
  const addButton = cell.locator(".ofx-addcomment");
  await expect(addButton).toBeVisible();
  await addButton.click();

  const editor = page.locator("#segment-1 .ofx-comment-editor");
  await expect(editor).toBeVisible();
  await editor.locator(".ofx-comment-input").fill("Guard looks right");
  await editor.locator(".ofx-comment-submit").click();

  await expect(
    page.locator("#segment-1 .ofx-thread-card").first(),
  ).toContainText("Guard looks right");

  const stored: unknown = await page.evaluate(() => {
    const raw = window.localStorage.getItem("ofx:notes:review_browser1");
    return raw === null ? null : (JSON.parse(raw) as unknown);
  });
  expect(stored).toEqual([
    expect.objectContaining({
      filePath: "src/model.rs",
      line: 2,
      body: "Guard looks right",
    }),
  ]);

  await page.reload();
  await expect(page.locator("html")).toHaveAttribute(
    "data-review-ready",
    "true",
  );
  await expect(page.locator("#segment-1")).toBeVisible();
  await expect(
    page.locator("#segment-1 .ofx-thread-card").first(),
  ).toContainText("Guard looks right");
});

test("JSON swap re-renders the new data without a reload", async ({ page }) => {
  await openFixture(page);
  await page.evaluate(() => {
    Reflect.set(window, "__swapMarker", "alive");
  });
  await page.evaluate(() => {
    const block = document.getElementById("run-data");
    if (!block) {
      throw new Error("run-data block missing");
    }
    const data = JSON.parse(block.textContent ?? "{}") as {
      segments: { title: string }[];
      prologue: { what: string };
    };
    data.segments[0]!.title = "Swapped segment title";
    data.prologue.what = "Swapped what text";
    block.textContent = JSON.stringify(data);
    const render = Reflect.get(window, "__openfoxRender") as
      | (() => void)
      | undefined;
    if (!render) {
      throw new Error("__openfoxRender missing");
    }
    render();
  });

  await expect(page.locator("#segment-1 .chtitle")).toHaveText(
    "Swapped segment title",
  );
  await expect(page.locator("#ofx-prologue-card")).toContainText(
    "Swapped what text",
  );
  const swappedTitle: unknown = await page.evaluate(() => {
    const data = Reflect.get(window, "__ofxData") as {
      segments?: readonly { title?: string }[];
    };
    return data?.segments?.[0]?.title;
  });
  expect(swappedTitle).toBe("Swapped segment title");
  const marker: unknown = await page.evaluate(() =>
    Reflect.get(window, "__swapMarker"),
  );
  expect(marker).toBe("alive");
  await expect(page.locator("#theme-toggle")).toHaveCount(1);
});

test("empty patches surface a no-diff banner instead of blank code", async ({
  page,
}) => {
  await openFixture(page);
  await expect(page.locator(".nodiff-banner")).toHaveCount(0);
  await page.evaluate(() => {
    const block = document.getElementById("run-data");
    if (!block) {
      throw new Error("run-data block missing");
    }
    const data = JSON.parse(block.textContent ?? "{}") as {
      files: { patch: string; renderedHtml: string }[];
    };
    data.files.forEach((f) => {
      f.patch = "";
      f.renderedHtml = "";
    });
    block.textContent = JSON.stringify(data);
    const render = Reflect.get(window, "__openfoxRender") as
      | (() => void)
      | undefined;
    if (!render) {
      throw new Error("__openfoxRender missing");
    }
    render();
  });
  await expect(page.locator(".nodiff-banner")).toBeVisible();
  await expect(page.locator(".nodiff-banner")).toContainText(
    "No diff embedded",
  );
});

test("theme v1 fixture loads offline with TUI chrome", async ({ page }) => {
  const v1Url: string = pathToFileURL(
    join(process.cwd(), "target/browser-fixtures/review-v1.html"),
  ).href;
  const { externalRequests, consoleErrors } = await openFixture(page, v1Url);
  await expect(page.locator("nav#tabs .tab")).toHaveCount(6);
  await expect(page.locator("#sb-left")).toHaveText("NORMAL");
  await expect(page.locator("#overview")).toBeVisible();
  const bg0: unknown = await page.evaluate(() =>
    getComputedStyle(document.documentElement)
      .getPropertyValue("--bg0")
      .trim(),
  );
  expect(bg0).toContain("08090b");
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});

test("theme v2 fixture loads offline with stage chrome and stage palette", async ({
  page,
}) => {
  const v2Url: string = pathToFileURL(
    join(process.cwd(), "target/browser-fixtures/review-v2.html"),
  ).href;
  const { externalRequests, consoleErrors } = await openFixture(page, v2Url);
  await expect(page.locator("header #ofx-logo")).toBeVisible();
  await expect(page.locator('#overview [data-nav="overview"]')).toBeVisible();
  const primary: unknown = await page.evaluate(() =>
    getComputedStyle(document.documentElement)
      .getPropertyValue("--primary")
      .trim(),
  );
  expect(primary).toContain(".13 145");
  expect(primary).not.toContain(".2 142");
  expect(externalRequests).toEqual([]);
  expect(consoleErrors).toEqual([]);
});
