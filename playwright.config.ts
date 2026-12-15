import { defineConfig } from "playwright/test";

// Todo 18: one headless project per engine. The fixture HTML is generated
// by the real Rust renderer in global-setup (render_with_diff; the CLI
// `render` command is IR-only until Todo 22 wires diff snapshots).
export default defineConfig({
  testDir: "./tests/browser",
  globalSetup: "./tests/browser/global-setup.ts",
  timeout: 30_000,
  workers: 1,
  reporter: [
    ["list"],
    ["html", { outputFolder: "target/playwright-report", open: "never" }],
  ],
  outputDir: "target/playwright-test-results",
  use: {
    headless: true,
  },
  projects: [
    { name: "chromium", use: { browserName: "chromium" } },
    { name: "firefox", use: { browserName: "firefox" } },
    { name: "webkit", use: { browserName: "webkit" } },
  ],
});
