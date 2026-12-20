#!/usr/bin/env python3
"""Audit the OpenFox GitHub workflows for the Todo 21 trust split.

Parses review.yml (unprivileged generation) and deploy.yml (trusted
publishing) with PyYAML and asserts, per file/job:

1. No workflow-level `permissions:` block (per-job only).
2. review.yml job permissions are exactly contents/pull-requests read.
3. The literal `SURGE_TOKEN` never appears in review.yml.
4. No privileged pull-request-target trigger in either file
   (structural check on the parsed `on:` mapping).
5. The skipped-fork marker branch exists in both files, and the
   fork-rerun comment marker exists in deploy.yml.
6. Every `uses:` action is pinned to a full 40-hex commit SHA.
7. deploy.yml triggers on workflow_run completion of `review`.
8. No write permission anywhere in review.yml jobs.

Extra Todo 21 assertions (9-11): review triggers carry the
opened/synchronize types plus the workflow_dispatch pr_number input;
deploy jobs hold the trusted contents write; review checkout steps
never reference a head ref/SHA.

Todo 22 assertions (19+): feedback.yml issue_comment trigger +
explicit bot guard + feedback marker + read-only permissions + no
SURGE_TOKEN; cleanup.yml pull_request closed + reconcile.yml
schedule triggers; per-job trusted permissions on cleanup/reconcile;
every uses: pinned in all three; no head checkout in any of the
three; default-branch registry + `deploy teardown` + pinned surge
via pnpm in cleanup/reconcile; feedback validate/regenerate CLI
strings; no npm/npx word in the five OpenFox workflows; deploy.yml
workflow_run also covers `feedback`.

Usage: audit-workflows.py [review.yml] [deploy.yml] [feedback.yml]
       [cleanup.yml] [reconcile.yml]
Defaults resolve under the repository root (parent of scripts/).
Exit 0 when every assertion passes, 1 otherwise.
"""

import re
import sys
from pathlib import Path

import yaml

PINNED_RE = re.compile(r"^[\w./-]+@[0-9a-f]{40}$")
ZERO_SHA = "0" * 40


def on_block(data):
    # YAML 1.1 parses the bare key `on` as boolean True.
    if "on" in data:
        return data["on"] or {}
    return data.get(True) or {}


def jobs_of(data):
    return data.get("jobs") or {}


def steps_of(job):
    return job.get("steps") or []


def all_uses(data):
    found = []
    for job in jobs_of(data).values():
        for step in steps_of(job):
            if isinstance(step, dict) and "uses" in step:
                found.append(str(step["uses"]))
    return found


class Auditor:
    def __init__(self):
        self.failures = []
        self.count = 0

    def check(self, label, ok, detail=""):
        self.count += 1
        status = "PASS" if ok else "FAIL"
        line = f"{status} {label}"
        if detail:
            line += f" ({detail})"
        print(line)
        if not ok:
            self.failures.append(label)


def main(argv):
    root = Path(__file__).resolve().parent.parent
    review_path = Path(argv[1]) if len(argv) > 1 else root / ".github/workflows/review.yml"
    deploy_path = Path(argv[2]) if len(argv) > 2 else root / ".github/workflows/deploy.yml"
    feedback_path = Path(argv[3]) if len(argv) > 3 else root / ".github/workflows/feedback.yml"
    cleanup_path = Path(argv[4]) if len(argv) > 4 else root / ".github/workflows/cleanup.yml"
    reconcile_path = (
        Path(argv[5]) if len(argv) > 5 else root / ".github/workflows/reconcile.yml"
    )

    auditor = Auditor()
    texts = {}
    docs = {}
    for label, path in (("review.yml", review_path), ("deploy.yml", deploy_path)):
        if not path.is_file():
            auditor.check(f"{label} exists", False, f"missing: {path}")
            continue
        texts[label] = path.read_text(encoding="utf-8")
        try:
            docs[label] = yaml.safe_load(texts[label]) or {}
        except yaml.YAMLError as err:
            auditor.check(f"{label} parses as YAML", False, str(err).splitlines()[0])
    if len(docs) < 2:
        print(f"AUDIT FAIL ({len(auditor.failures)} failing assertions)")
        return 1

    review = docs["review.yml"]
    deploy = docs["deploy.yml"]
    review_text = texts["review.yml"]
    deploy_text = texts["deploy.yml"]

    # --- Todo 21 assertions -------------------------------------------

    # 1. No workflow-level permissions block in either file.
    for label, doc in (("review.yml", review), ("deploy.yml", deploy)):
        auditor.check(
            f"1. no workflow-level permissions in {label}",
            "permissions" not in doc,
        )

    # 2. review.yml job permissions exactly the read-only set.
    expected_review_perms = {"contents": "read", "pull-requests": "read"}
    review_jobs = jobs_of(review)
    auditor.check("2. review.yml declares jobs", bool(review_jobs))
    for job_name, job in review_jobs.items():
        auditor.check(
            f"2. review job '{job_name}' permissions exactly read-only set",
            job.get("permissions") == expected_review_perms,
            f"got {job.get('permissions')!r}",
        )

    # 8. No write permission anywhere in review.yml jobs.
    write_found = [
        f"{job_name}:{perm}={value}"
        for job_name, job in review_jobs.items()
        for perm, value in (job.get("permissions") or {}).items()
        if value == "write"
    ]
    auditor.check(
        "8. no write permission in review.yml jobs",
        not write_found,
        ", ".join(write_found),
    )

    # 3. Deployment secret string absent from the unprivileged file.
    auditor.check(
        "3. no SURGE_TOKEN reference in review.yml",
        "SURGE_TOKEN" not in review_text,
    )

    # 4. No privileged pull-request-target trigger (structural).
    for label, doc in (("review.yml", review), ("deploy.yml", deploy)):
        auditor.check(
            f"4. no pull_request_target trigger in {label}",
            "pull_request_target" not in on_block(doc),
            f"triggers: {sorted(str(k) for k in on_block(doc))}",
        )

    # 5. Skipped-marker branch in both files; rerun marker in deploy.
    auditor.check(
        "5. skipped-fork-no-secret branch present in review.yml",
        "skipped-fork-no-secret" in review_text,
    )
    auditor.check(
        "5. skipped-fork-no-secret branch present in deploy.yml",
        "skipped-fork-no-secret" in deploy_text,
    )
    auditor.check(
        "5. fork-rerun comment marker present in deploy.yml",
        "openfox-fork-rerun" in deploy_text,
    )

    # 6. Every uses: pinned to a full 40-hex immutable SHA.
    for label, doc in (("review.yml", review), ("deploy.yml", deploy)):
        uses = all_uses(doc)
        unpinned = [u for u in uses if not PINNED_RE.match(u) or ZERO_SHA in u]
        auditor.check(
            f"6. every uses: pinned to 40-hex SHA in {label}",
            bool(uses) and not unpinned,
            f"{len(uses)} actions; unpinned: {unpinned}",
        )

    # 7. deploy.yml triggers on workflow_run completion of review.
    deploy_on = on_block(deploy)
    run_cfg = deploy_on.get("workflow_run") or {}
    auditor.check(
        "7. deploy.yml workflow_run trigger on 'review' completed",
        "review" in (run_cfg.get("workflows") or [])
        and "completed" in (run_cfg.get("types") or []),
        f"got {run_cfg!r}",
    )

    # 9. review triggers: pull_request opened/synchronize + dispatch input.
    review_on = on_block(review)
    pr_cfg = review_on.get("pull_request") or {}
    auditor.check(
        "9. review.yml pull_request types include opened+synchronize",
        {"opened", "synchronize"} <= set(pr_cfg.get("types") or []),
        f"got {pr_cfg.get('types')!r}",
    )
    dispatch_cfg = review_on.get("workflow_dispatch") or {}
    pr_input = (dispatch_cfg.get("inputs") or {}).get("pr_number") or {}
    auditor.check(
        "9. review.yml workflow_dispatch pr_number input required",
        pr_input.get("required") is True,
        f"got {pr_input!r}",
    )

    # 10. Trusted deploy job holds the registry contents write.
    deploy_has_contents_write = any(
        (job.get("permissions") or {}).get("contents") == "write"
        for job in jobs_of(deploy).values()
    )
    auditor.check(
        "10. deploy.yml job holds contents: write (registry)",
        deploy_has_contents_write,
    )

    # 11. Review checkout steps never take a PR-head ref.
    head_refs = []
    for job in review_jobs.values():
        for step in steps_of(job):
            if not isinstance(step, dict):
                continue
            uses = str(step.get("uses", ""))
            if "checkout" in uses:
                ref = str((step.get("with") or {}).get("ref", ""))
                if "head" in ref:
                    head_refs.append(ref)
    auditor.check(
        "11. review.yml checkout steps never reference head code",
        not head_refs,
        ", ".join(head_refs),
    )

    # --- Todo 22 assertions -------------------------------------------

    new_docs = {}
    new_texts = {}
    for label, path in (
        ("feedback.yml", feedback_path),
        ("cleanup.yml", cleanup_path),
        ("reconcile.yml", reconcile_path),
    ):
        if not path.is_file():
            auditor.check(f"22. {label} exists", False, f"missing: {path}")
            continue
        new_texts[label] = path.read_text(encoding="utf-8")
        try:
            new_docs[label] = yaml.safe_load(new_texts[label]) or {}
        except yaml.YAMLError as err:
            auditor.check(f"22. {label} parses as YAML", False, str(err).splitlines()[0])

    # 22 (cont). No workflow-level permissions in the three new files.
    for label, doc in new_docs.items():
        auditor.check(
            f"22. no workflow-level permissions in {label}",
            "permissions" not in doc,
        )

    # 19. feedback triggers: issue_comment created + dispatch inputs.
    if "feedback.yml" in new_docs:
        feedback = new_docs["feedback.yml"]
        feedback_on = on_block(feedback)
        ic_cfg = feedback_on.get("issue_comment") or {}
        auditor.check(
            "19. feedback.yml issue_comment types include created",
            "created" in (ic_cfg.get("types") or []),
            f"got {ic_cfg.get('types')!r}",
        )
        dispatch_inputs = (feedback_on.get("workflow_dispatch") or {}).get("inputs") or {}
        for input_name in ("pr_number", "comment_id"):
            auditor.check(
                f"19. feedback.yml workflow_dispatch {input_name} input required",
                (dispatch_inputs.get(input_name) or {}).get("required") is True,
                f"got {dispatch_inputs.get(input_name)!r}",
            )
        # 20. Explicit bot-recursion guard (D10) on the feedback job.
        auditor.check(
            "20. feedback.yml explicit bot guard != 'Bot'",
            "github.event.comment.user.type != 'Bot'" in new_texts["feedback.yml"],
        )
        # 21. Documented feedback marker (fox-github FEEDBACK_MARKER).
        auditor.check(
            "21. feedback marker literal present in feedback.yml",
            "<!-- openfox:feedback -->" in new_texts["feedback.yml"],
        )
        # 23. Feedback jobs read-only (exact set, no write anywhere).
        expected_fb_perms = {
            "contents": "read",
            "pull-requests": "read",
            "issues": "read",
        }
        fb_jobs = jobs_of(feedback)
        auditor.check("23. feedback.yml declares jobs", bool(fb_jobs))
        for job_name, job in fb_jobs.items():
            auditor.check(
                f"23. feedback job '{job_name}' permissions exactly read-only set",
                job.get("permissions") == expected_fb_perms,
                f"got {job.get('permissions')!r}",
            )
        # 24. Deployment secret never reaches the unprivileged file.
        auditor.check(
            "24. no SURGE_TOKEN reference in feedback.yml",
            "SURGE_TOKEN" not in new_texts["feedback.yml"],
        )
        # 32. Validate + regenerate CLI seam strings.
        for needle in ("feedback validate", "--registry-file", "--feedback", "--generation"):
            auditor.check(
                f"32. feedback.yml contains {needle!r}",
                needle in new_texts["feedback.yml"],
            )

    # 25. Cleanup/reconcile triggers.
    if "cleanup.yml" in new_docs:
        pr_cfg = (on_block(new_docs["cleanup.yml"]).get("pull_request") or {})
        auditor.check(
            "25. cleanup.yml pull_request types include closed",
            "closed" in (pr_cfg.get("types") or []),
            f"got {pr_cfg.get('types')!r}",
        )
    if "reconcile.yml" in new_docs:
        sched = on_block(new_docs["reconcile.yml"]).get("schedule") or []
        auditor.check(
            "25. reconcile.yml schedule cron trigger present",
            bool(sched) and all("cron" in entry for entry in sched),
            f"got {sched!r}",
        )

    # 26. Trusted cleanup/reconcile jobs hold exactly contents write.
    expected_trusted_perms = {"contents": "write", "pull-requests": "read"}
    for label in ("cleanup.yml", "reconcile.yml"):
        if label not in new_docs:
            continue
        for job_name, job in jobs_of(new_docs[label]).items():
            auditor.check(
                f"26. {label} job '{job_name}' permissions exactly trusted set",
                job.get("permissions") == expected_trusted_perms,
                f"got {job.get('permissions')!r}",
            )

    # 27. Every uses: pinned in the three new files.
    for label, doc in new_docs.items():
        uses = all_uses(doc)
        unpinned = [u for u in uses if not PINNED_RE.match(u) or ZERO_SHA in u]
        auditor.check(
            f"27. every uses: pinned to 40-hex SHA in {label}",
            bool(uses) and not unpinned,
            f"{len(uses)} actions; unpinned: {unpinned}",
        )

    # 28. Checkout steps never take a PR-head ref in the new files.
    for label, doc in new_docs.items():
        head_refs = []
        for job in jobs_of(doc).values():
            for step in steps_of(job):
                if not isinstance(step, dict):
                    continue
                if "checkout" in str(step.get("uses", "")):
                    ref = str((step.get("with") or {}).get("ref", ""))
                    if "head" in ref:
                        head_refs.append(ref)
        auditor.check(
            f"28. {label} checkout steps never reference head code",
            not head_refs,
            ", ".join(head_refs),
        )

    # 29. Default-branch registry + teardown CLI + pinned surge strings.
    if "feedback.yml" in new_texts:
        auditor.check(
            "29. feedback.yml loads registry via contents API (default branch)",
            "contents/.openfox/registry.json" in new_texts["feedback.yml"],
        )
    for label in ("cleanup.yml", "reconcile.yml"):
        if label not in new_texts:
            continue
        for needle in (".openfox/registry.json", "deploy teardown", "surge@0.59.0", "pnpm"):
            auditor.check(
                f"29. {label} contains {needle!r}",
                needle in new_texts[label],
            )

    # 30. No npm/npx word in the five OpenFox workflows (pnpm only).
    npm_re = re.compile(r"\b(?:npm|npx)\b")
    all_texts = {**texts, **new_texts}
    for label in ("review.yml", "deploy.yml", "feedback.yml", "cleanup.yml", "reconcile.yml"):
        if label in all_texts:
            auditor.check(
                f"30. no npm/npx in {label}",
                not npm_re.search(all_texts[label]),
            )

    # 31. Trusted deploy also publishes feedback regenerations.
    auditor.check(
        "31. deploy.yml workflow_run workflows include 'feedback'",
        "feedback" in (run_cfg.get("workflows") or []),
        f"got {run_cfg} workflows={run_cfg.get('workflows')!r}",
    )

    # 33. No privileged pull-request-target trigger in the new files.
    for label, doc in new_docs.items():
        auditor.check(
            f"33. no pull_request_target trigger in {label}",
            "pull_request_target" not in on_block(doc),
            f"triggers: {sorted(str(k) for k in on_block(doc))}",
        )

    if auditor.failures:
        print(f"AUDIT FAIL ({len(auditor.failures)} of {auditor.count} assertions failed)")
        for failure in auditor.failures:
            print(f"  FAILED: {failure}")
        return 1
    print(f"AUDIT PASS ({auditor.count} assertions)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
