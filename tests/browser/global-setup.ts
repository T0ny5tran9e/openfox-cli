import { execFileSync } from "node:child_process";

// Regenerate the browser fixture through the real renderer before any
// test runs, so the suite always exercises current openfox-render output
// (default theme asset, feedback shim, and hash-locked scripts). The
// v1/v2 smoke tests additionally generate their theme fixtures under
// target/ (gitignored) via the example's optional theme argument.
export default function globalSetup(): void {
  const generate = (out: string, theme?: string): void => {
    const args = [
      "run",
      "-q",
      "-p",
      "openfox-render",
      "--example",
      "gen_browser_fixture",
      "--",
      out,
    ];
    if (theme !== undefined) {
      args.push(theme);
    }
    execFileSync("cargo", args, { cwd: process.cwd(), stdio: "inherit" });
  };
  generate("tests/browser/fixtures/review.html");
  generate("target/browser-fixtures/review-v1.html", "v1");
  generate("target/browser-fixtures/review-v2.html", "v2");
}
