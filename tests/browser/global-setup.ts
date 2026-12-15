import { execFileSync } from "node:child_process";

// Regenerate the browser fixture through the real renderer before any
// test runs, so the suite always exercises current fox-render output
// (including the Todo 18 feedback.js wiring and dual-hash CSP).
export default function globalSetup(): void {
  execFileSync(
    "cargo",
    [
      "run",
      "-q",
      "-p",
      "fox-render",
      "--example",
      "gen_browser_fixture",
      "--",
      "tests/browser/fixtures/review.html",
    ],
    { cwd: process.cwd(), stdio: "inherit" },
  );
}
