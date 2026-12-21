# Markdown export experiment

Status: implemented as `openfox render --format md`
(`crates/openfox-render/src/md.rs` consuming `run_data::build` output,
skeleton `assets/review-template.md`). This note is kept as the design
record: a prototype converter first turned a real `review.html` into
an equivalent `review.md` and the decisions below are what shipped.

Artifacts produced by the experiment:

- `crates/openfox-render/assets/review-template.md` — the MD skeleton
  (token style mirrors the HTML renderer's `@@OPENFOX_*@@` injection).
- Prototype converter (stdlib Python, external test-area only — the `TEST_AREA/` paths, sizes, and hash below are historical prototype artifacts, not files in this tree):
  `TEST_AREA/prototypes/polar-testArea/polar-openfox-testArea/.openfox/json-to-md.py`
  — input is the raw JSON embedded in `review.html` as `#run-data`,
  extracted verbatim to `run-data.json` in the same folder (505,751
  bytes). The pipeline is **JSON → MD**, not HTML → MD: the HTML file
  is never parsed (verified: regenerating from `run-data.json` alone
  produces a byte-identical `review.md`, sha256 `3814db22…`).
- Its sample output (same folder): `review.md` — 24 KB / 583 lines for a
  3.9 MB `review.html` carrying the same review.

## Core decision: export from run-data, never from rendered HTML

`review.html` is a shell: the prose and diffs live in the embedded
`#run-data` JSON (built by `crates/openfox-render/src/run_data.rs`),
and the visible diffs are Pierre-style `renderedHtml` blobs generated
from the patch text. Scraping that HTML back to text would be lossy
and fragile. Instead the converter reads `#run-data` and emits MD from
the same fields the HTML template renders from
(`run`, `prologue`, `segments`, `files[].patch`, `findings`). A Rust
implementation should consume the run-data `serde_json::Value` (or the
`Review` + `DiffSnapshot` inputs to `run_data::build`) so HTML and MD
exports share one source of truth and cannot drift in content.

## Route → section mapping

The HTML app has routes `overview`, `segment-N`…, `files`, `raw-diff`,
`data`. MD is linear, so the experiment serializes them in order:

| HTML route / run-data field | MD section |
| --- | --- |
| `<title>` / `ir.summary.title`, `run`, `ir` | YAML frontmatter + H1 + Contents |
| `prologue` (`what`, `why`, `rootCause`, `diagram`, `keyChanges`, `focusAreas`, `complexity`) | `## Overview` |
| `segments[]` (`summary`, `riskLevel`, `riskReasons`, `keyChanges[].lineRefs`, `files`, `clearanceNote`) | `## Segments`, one `### N. title` each |
| `findings[]` (also summarized in Overview in HTML) | `## Findings` (own section, linked from Contents) |
| `files[]` inventory | `## Files` table (file, status, +/−) |
| `files[].patch` | `## Raw diff`, one fenced `diff` block per file |
| `data` route (raw run-data JSON incl. embedded `ir`) | **omitted** — see below |

## Decisions worth keeping

1. **Frontmatter carries identity, the H1 carries the title.**
   `review_id`, `repository`, `base_sha`, `head_sha`, `generated_at`,
   `schema_version`, `quality`, and totals go in YAML because they are
   machine-consumed values; the prose starts at the H1. Title is
   YAML-quoted only when needed (a plain scalar containing no `: `).
   Note `run.repoFull` is `/local` when the IR owner is empty — strip
   the leading `/` (or use `repository.name`) so frontmatter stays sane.

2. **Segment summaries are emitted verbatim, diagrams once.**
   `segments[].mermaid` is *extracted from* `summary` by `run_data.rs`;
   re-emitting it would duplicate the diagram. In the sample, both
   mermaid blocks appear exactly once, inside their segment summaries,
   as ` ```mermaid ` fences that GitHub renders natively. The one
   sanctioned edit to summary text: inside mermaid fences the exporter
   drops any `%%{init}` directive (breaks GitHub dark mode) and inserts
   `accTitle:`/`accDescr:` accessibility lines after the diagram-type
   line when absent. Everything else stays byte-for-byte.

3. **Diffs appear once, under Raw diff; segments link to them.**
   HTML shows segment-filtered diffs (`segments[].segmentHtml[].renderedHtml`),
   rebuilt per segment. Repeating filtered patches per segment in MD
   duplicates any file touched by two segments and bloats the document.
   The experiment instead gives each file one full `patch` in Raw diff
   and links segment file lists to it (`[diff](#…)`). Tradeoff: MD
   readers lose the segment-scoped hunk isolation the HTML shows; a
   Rust exporter *could* regenerate filtered patches from
   `hunk_refs` + snapshot (the logic exists in `file_view_html`), but
   the experiment favours one copy. Revisit if segment-scoped diffs in
   MD turn out to matter.

4. **Code fences are adaptive.**
   Evidence snippets and patches may themselves contain triple backticks
   (the sample's `COMPARISON.md` patch contains a ```` ```bash ```` block).
   The fence length is `max(3, longest backtick run in body + 1)`, so
   content can never break out of its block. Evidence blocks get a
   language tag inferred from the finding's file extension; patches
   always use `diff`.

5. **Anchors assume GitHub-flavored rendering.** Internal links use
   GitHub-style heading slugs (lowercase, punctuation removed —
   including `/` and `.` in paths, so `server/polar/product/schemas.py`
   slugs to `serverpolarproductschemaspy` — ugly but correct on
   GitHub), with `-1`/`-2` suffixes on duplicate headings. Explicit
   `<a id>` anchors would be renderer-portable but add visible clutter
   in raw MD; left as an open question below.

6. **Numbers and statuses stay textual and greppable.** `+171`/`−44`
   totals, per-file `+8/−0`, `risk: medium`, `severity: warning`,
   `path:16–20`, `confidence 85%`. Empty collections render
   an explicit `_No findings._` / `_No files._` rather than a dangling
   heading; binary files and IR-only renders (empty `patch`) say so in
   prose instead of emitting an empty fence.

7. **GitHub-flavored features, no emoji (template v2).** Style rules
   adapted from the markdown-master skill (full list in the template
   header) and tuned for generated reviews:
   - Finding severity becomes a GitHub alert (`critical` → `[!CAUTION]`,
     `warning` → `[!WARNING]`, `info` → `[!NOTE]`) carrying location,
     confidence, and id; `clearanceNote` uses `[!TIP]`.
   - Evidence blocks sit in `<details>` collapsibles (blank line after
     `<summary>`); diffs stay expanded — collapsing the primary review
     content would be anti-purpose. Segment key changes render as
     `- [ ]` task-list items, mirroring their checkable state in HTML
     (a fresh export always starts unchecked; per-item state is not in
     run-data).
   - The Files table right-aligns numeric columns (`---:`).
   - **No emoji anywhere** — headings, lists, alerts, generated mermaid
     labels. This overrides markdown-master's H2-emoji and diagram-node
     emoji conventions: generated reviews must stay plain, greppable
     text in every renderer.
   - Deviations from markdown-master, deliberate: no `---` after each
     `</details>` (one per finding/file would add pure noise to a
     generated document; headings already separate sections),
     sentence-case applies only to exporter-owned labels — IR-provided
     titles and prose are never re-cased — and the no-trailing-
     whitespace rule yields inside patch fences, where a lone space is
     a verbatim unified-diff context marker that must not be stripped.

## Deliberately excluded (lossy by design)

- **`renderedHtml` diff views, CSS/JS chrome, tabs, keyboard shortcuts,
  viewer-state marks** — presentation, not content. This is the whole
  3.9 MB → 24 KB reduction.
- **`data` route / embedded raw IR JSON** — MD is a reading/sharing
  format; the IR already exists as `review.json` input. Embedding it
  would dwarf the document and duplicate `ir` inside `ir`.
- **Reviewer feedback** — not part of run-data (`review.threads` is
  `[]`); `feedback.json` is a separate artifact in its own schema. In
  the sample test area its `review_id` belongs to an earlier run than
  the HTML's, which is exactly why it must not be merged silently.

## Rust implementation (shipped)

- `crates/openfox-render/src/md.rs` beside `run_data.rs`:
  `render_md` / `render_md_with_diff` /
  `render_md_with_diff_and_contents` reusing `run_data::build(...)`
  output so both exporters read identical input; skeleton via
  `include_str!("../assets/review-template.md")` with single-pass
  `@@TOKEN@@` replacement (inserted values are never rescanned, so
  token-shaped IR text stays literal); per-section builders on the
  run-data `Value`.
- CLI: `openfox render --format md` writes markdown to `--output`;
  default stays HTML. `openfox show` still exports HTML only.
- Credential refusal is shared: `check_credentials` in `lib.rs` runs
  before either exporter emits, fail-closed.
- Tests: `markdown_*` cases in
  `crates/openfox-render/tests/render.rs` and
  `render_format_md_*` / `render_unknown_format_*` in
  `crates/openfox-cli/tests/cli.rs`, covering frontmatter, alerts,
  collapsible evidence, mermaid accessibility, patch-once semantics,
  credential refusal, and token-rescan safety.

## Open questions

- Slug anchors (GitHub-only) vs explicit `<a id>` anchors (portable,
  noisier in source) vs no deep links at all.
- Segment-filtered patches in MD, or the single Raw diff copy?
- Should `--format md` also accept a standalone run-data JSON file
  (the prototype's input), or only IR + diff like HTML render?
- Evidence language inference: extension map (prototype) vs always
  plain fences.

## Verification performed

Prototype output was checked against the source `run-data.json`:
all 3 segment summaries verbatim modulo the injected mermaid
accessibility lines (mermaid fences exactly once each), all 3 findings
with bodies and evidence, all 11 file patches verbatim, prologue key
changes/focus areas present, YAML frontmatter parses (also clean under
markdown-master's `yaml-frontmatter-check.py`), all internal anchors
resolve to headings, zero emoji, and pandoc parses the file as
GitHub-flavored markdown (alert/task-list/details markup present in
the HTML output). The markdown-master `mermaid-diag.js` heuristic
checker reports all diagrams valid (deep parser validation needs the
skill's `jsdom` dependency, not installed here). No `@@TOKEN@@`
placeholders remain (the only `@@` strings are diff hunk headers
inside patch bodies, as expected).
