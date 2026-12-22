<!--
  OpenFox review markdown template (see docs/md-export-experiment.md).

  Skeleton for `openfox render --format md`. The HTML renderer
  injects @@OPENFOX_*@@ tokens into the themev*.html templates (lib.rs);
  this skeleton uses the same convention: each @@TOKEN@@ below is
  filled by a small builder in Rust (no template-engine dependency):
    @@TITLE@@ @@REVIEW_ID@@ @@REPO@@ @@BASE_SHA@@ @@HEAD_SHA@@
    @@GENERATED_AT@@ @@SCHEMA_VERSION@@ @@QUALITY@@
    @@FILE_COUNT@@ @@SEGMENT_COUNT@@ @@ADDITIONS@@ @@DELETIONS@@
    @@TOC@@ @@OVERVIEW@@ @@SEGMENTS@@ @@FINDINGS@@ @@FILES@@ @@RAW_DIFF@@
  Per-item shapes (segment / finding / file rows) live in the
  builders in src/md.rs and are documented in
  docs/md-export-experiment.md.

  Source of every value: the run-data JSON the HTML template renders
  from (run_data.rs) — i.e. Review IR + diff snapshot. An MD exporter
  must consume that same document (not scrape the HTML), so HTML and
  MD can never disagree about content.

  Style rules (adapted from the markdown-master skill, tuned for a
  machine-generated review document; rationale in
  docs/md-export-experiment.md):
  - No emoji anywhere: not in headings, lists, alerts, or generated
    mermaid labels. (This overrides markdown-master's H2-emoji rule;
    generated reviews must stay plain, greppable text.)
  - Exactly one H1; ATX headings, no skipped levels, blank line
    before/after every heading and block; single trailing newline.
  - GitHub-flavored markdown only: `> [!NOTE|TIP|IMPORTANT|WARNING|
    CAUTION]` alerts, `<details>` collapsibles (blank line after
    `<summary>`), `- [ ]` task lists, tables with alignment row
    (numbers right-aligned), and ```mermaid fences (GitHub renders
    them natively).
  - Mermaid blocks: no %%{init} directives (break GitHub dark mode),
    no inline styles, and every source diagram gains accTitle +
    accDescr accessibility lines at export (source prose is otherwise
    verbatim). Never emit ASCII-art diagrams.
  - Lists use `-` with 2-space nesting indent; fenced code always
    carries a language tag (diff/evidence) and an adaptive fence
    length; file paths/ids are inline code; bold only for run-in
    labels and list lead-ins.
  - Data-provided text (segment titles, summaries, finding bodies) is
    emitted as authored — sentence-case and wording rules apply only
    to exporter-owned headings/labels, never to IR content.
-->
---
title: @@TITLE@@
review_id: @@REVIEW_ID@@
repository: @@REPO@@
base_sha: @@BASE_SHA@@
head_sha: @@HEAD_SHA@@
generated_at: @@GENERATED_AT@@
schema_version: @@SCHEMA_VERSION@@
quality: @@QUALITY@@
totals:
  files: @@FILE_COUNT@@
  segments: @@SEGMENT_COUNT@@
  additions: @@ADDITIONS@@
  deletions: @@DELETIONS@@
---

# @@TITLE@@

@@TOC@@

## Overview

@@OVERVIEW@@

## Segments

@@SEGMENTS@@

## Findings

@@FINDINGS@@

## Files

@@FILES@@

## Raw diff

@@RAW_DIFF@@
