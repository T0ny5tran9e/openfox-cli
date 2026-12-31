import * as cp from "child_process";
import * as path from "path";
import * as vscode from "vscode";

/**
 * Thin OpenFox VS Code client.
 * - spawns `openfox review --json` and renders findings in Problems panel
 * - spawns `openfox serve` (loopback) and loads it in a webview walkthrough
 * - can spawn `openfox mcp` stdio server for MCP-capable hosts
 *
 * NO review logic in TS: all review/graph computation happens in the `openfox` binary.
 */

let diagnostics: vscode.DiagnosticCollection;
let serveProc: cp.ChildProcessWithoutNullStreams | undefined;

function cfg<T>(key: string, fallback: T): T {
  return vscode.workspace.getConfiguration("openfox").get<T>(key, fallback);
}

function openfoxBin(): string {
  return cfg<string>("binaryPath", "openfox");
}

function repoPath(): string {
  const configured = cfg<string>("repoPath", "");
  if (configured && configured.trim().length > 0) return configured;
  const folder = vscode.workspace.workspaceFolders?.[0];
  return folder?.uri.fsPath ?? process.cwd();
}

type Finding = {
  id?: string;
  severity?: string;
  category?: string;
  title?: string;
  message?: string;
  file?: string;
  path?: string;
  line?: number;
  start_line?: number;
  end_line?: number;
};

type ReviewJson = {
  status?: string;
  review?: { findings?: Finding[] };
  findings?: Finding[];
};

function severityToDiagnostic(sev: string | undefined): vscode.DiagnosticSeverity {
  switch ((sev ?? "").toLowerCase()) {
    case "error":
    case "critical":
    case "high":
      return vscode.DiagnosticSeverity.Error;
    case "warning":
    case "medium":
      return vscode.DiagnosticSeverity.Warning;
    case "info":
    case "low":
      return vscode.DiagnosticSeverity.Information;
    default:
      return vscode.DiagnosticSeverity.Hint;
  }
}

function asFindings(payload: ReviewJson): Finding[] {
  if (Array.isArray(payload.findings)) return payload.findings;
  if (Array.isArray(payload.review?.findings)) return payload.review!.findings!;
  return [];
}

async function runReview(): Promise<void> {
  const bin = openfoxBin();
  const repo = repoPath();
  const output = vscode.window.createOutputChannel("OpenFox");
  output.appendLine(`[openfox] running: ${bin} review --json --repo ${repo}`);

  // Spawn openfox review --json (read-only local review). No review logic in TS.
  const child = cp.spawn(bin, ["review", "--json", "--repo", repo], {
    cwd: repo,
    env: process.env,
  });

  let stdout = "";
  let stderr = "";
  child.stdout.on("data", (d: Buffer) => (stdout += d.toString("utf8")));
  child.stderr.on("data", (d: Buffer) => (stderr += d.toString("utf8")));

  const code: number = await new Promise((resolve) => {
    child.on("error", (err) => {
      output.appendLine(`[openfox] spawn error: ${err.message}`);
      resolve(127);
    });
    child.on("close", (c) => resolve(c ?? 1));
  });

  if (stderr.trim()) output.appendLine(`[openfox] stderr: ${stderr.trim()}`);
  output.appendLine(`[openfox] exit ${code}`);

  diagnostics.clear();
  let payload: ReviewJson;
  try {
    payload = JSON.parse(stdout) as ReviewJson;
  } catch {
    void vscode.window.showWarningMessage(
      "OpenFox: could not parse review JSON output (see OpenFox output channel)."
    );
    output.appendLine(`[openfox] raw stdout: ${stdout.slice(0, 4000)}`);
    return;
  }

  const findings = asFindings(payload);
  const byFile = new Map<string, vscode.Diagnostic[]>();

  for (const f of findings) {
    const file = f.file ?? f.path;
    if (!file) continue;
    const line = Math.max(0, (f.line ?? f.start_line ?? 1) - 1);
    const endLine = Math.max(line, (f.end_line ?? line + 1) - 1);
    const range = new vscode.Range(line, 0, endLine, 0);
    const msg = `[${f.severity ?? "info"}${f.category ? "/" + f.category : ""}] ${f.title ?? f.message ?? f.id ?? "finding"}`;
    const diag = new vscode.Diagnostic(range, msg, severityToDiagnostic(f.severity));
    diag.source = "openfox";
    diag.code = f.id;
    const abs = path.isAbsolute(file) ? file : path.join(repo, file);
    const list = byFile.get(abs) ?? [];
    list.push(diag);
    byFile.set(abs, list);
  }

  for (const [file, diags] of byFile.entries()) {
    diagnostics.set(vscode.Uri.file(file), diags);
  }

  void vscode.window.showInformationMessage(
    `OpenFox: ${findings.length} finding(s) loaded into Problems panel.`
  );
}

async function openWalkthrough(): Promise<void> {
  const bin = openfoxBin();
  const repo = repoPath();

  // Start loopback serve (read-only local HTML). No review logic in TS.
  // We rely on the existing `openfox serve` command; if not present the webview shows the error.
  if (!serveProc) {
    serveProc = cp.spawn(bin, ["serve", "--repo", repo], { cwd: repo, env: process.env });
    serveProc.on("error", () => {
      serveProc = undefined;
    });
    serveProc.on("close", () => {
      serveProc = undefined;
    });
  }

  // Default loopback URL; the serve command prints the actual URL on stderr/stdout.
  // The webview loads loopback only (no external network).
  const url = "http://127.0.0.1:8787/";
  const panel = vscode.window.createWebviewPanel(
    "openfoxWalkthrough",
    "OpenFox Walkthrough",
    vscode.ViewColumn.Beside,
    { enableScripts: false }
  );
  panel.webview.html = `<!doctype html><html><body style="font-family:sans-serif;padding:16px;">
  <h3>OpenFox Walkthrough</h3>
  <p>This webview loads the local OpenFox review via loopback <code>openfox serve</code> (no external network).</p>
  <p>Start: <code>${bin} serve --repo ${escapeHtml(repo)}</code></p>
  <p>Then open: <a href="${url}">${url}</a></p>
  <iframe src="${url}" style="width:100%;height:80vh;border:1px solid #ccc;" title="OpenFox"></iframe>
  </body></html>`;
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

// Exposed for MCP-capable environments: spawn `openfox mcp` stdio server (thin client, no review logic).
export function spawnMcpServer(bin: string, repo: string): cp.ChildProcessWithoutNullStreams {
  return cp.spawn(bin, ["mcp"], { cwd: repo, env: process.env, stdio: ["pipe", "pipe", "pipe"] });
}

export function activate(context: vscode.ExtensionContext): void {
  diagnostics = vscode.languages.createDiagnosticCollection("openfox");
  context.subscriptions.push(diagnostics);
  context.subscriptions.push(
    vscode.commands.registerCommand("openfox.runReview", () => void runReview()),
    vscode.commands.registerCommand("openfox.openWalkthrough", () => void openWalkthrough()),
    { dispose: () => { if (serveProc && !serveProc.killed) serveProc.kill(); } }
  );
}

export function deactivate(): void {
  if (serveProc && !serveProc.killed) serveProc.kill();
}
