#!/usr/bin/env python3
"""Prune older GitHub Actions artifacts atomically per workflow run.

Policy (applied to non-expired artifacts, grouped by workflow run):
  1. Always retain the current run (`GITHUB_RUN_ID`) and count it toward budgets.
  2. Delete older runs older than `MAX_ARTIFACTS_DAYS` (default: 5).
  3. Per branch, keep the newest run plus any earlier runs that fit within
     `MAX_BRANCH_ARTIFACTS_MB` (default: 25 MB); delete older runs on that branch.
  4. Across the entire repository, keep runs newest-first within
     `MAX_ARTIFACTS_MB` (default: 250 MB); delete older runs beyond that cap.
"""

import concurrent.futures
from datetime import datetime, timedelta, timezone
import json
import os
import subprocess
import sys


def parse_iso8601(ts: str) -> datetime | None:
    if not ts:
        return None
    try:
        return datetime.fromisoformat(ts.replace("Z", "+00:00"))
    except ValueError:
        return None


def _parse_int_env(name: str, default: int) -> int:
    raw = os.environ.get(name, str(default))
    try:
        return int(raw)
    except ValueError:
        print(
            f"Warning: invalid {name}={raw!r}, falling back to {default}.",
            file=sys.stderr,
        )
        return default


def _format_mb(byte_count: int) -> str:
    mb = byte_count / (1024 * 1024)
    return f"{int(mb)}" if mb.is_integer() else f"{mb:.1f}"


def select_artifacts_to_prune(
    artifacts: list[dict],
    *,
    now: datetime,
    max_bytes: int,
    max_branch_bytes: int,
    max_days: int,
    current_run_id: str | None = None,
) -> tuple[list[dict], list[tuple[dict, str]]]:
    """Partition non-expired artifacts into (keep, delete_with_reason) atomically by run."""
    active = [a for a in artifacts if not a.get("expired", False)]
    if not active:
        return [], []

    cutoff_time = now - timedelta(days=max_days)
    max_mb_label = _format_mb(max_bytes)
    max_branch_mb_label = _format_mb(max_branch_bytes)

    runs: dict[str, dict] = {}
    for artifact in active:
        wf_run = artifact.get("workflow_run") or {}
        raw_run_id = wf_run.get("id")
        run_id = str(raw_run_id) if raw_run_id is not None else f"artifact-{artifact['id']}"
        branch = wf_run.get("head_branch") or "<unknown>"

        group = runs.get(run_id)
        if group is None:
            group = {
                "run_id": run_id,
                "branch": branch,
                "created_at": "",
                "size_bytes": 0,
                "artifacts": [],
            }
            runs[run_id] = group

        group["artifacts"].append(artifact)
        group["size_bytes"] += artifact.get("size_in_bytes", 0)
        created_at = artifact.get("created_at", "")
        if created_at > group["created_at"]:
            group["created_at"] = created_at
        if group["branch"] == "<unknown>" and branch != "<unknown>":
            group["branch"] = branch

    current_run_key = str(current_run_id) if current_run_id else None
    sorted_runs = sorted(
        runs.values(),
        key=lambda g: (
            current_run_key is not None and g["run_id"] == current_run_key,
            g["created_at"],
            g["run_id"],
        ),
        reverse=True,
    )

    global_bytes = 0
    branch_bytes: dict[str, int] = {}
    branch_kept_runs: dict[str, int] = {}
    keep: list[dict] = []
    delete: list[tuple[dict, str]] = []

    for group in sorted_runs:
        run_id = group["run_id"]
        branch = group["branch"]
        size_bytes = group["size_bytes"]
        created_dt = parse_iso8601(group["created_at"])
        is_current = current_run_key is not None and run_id == current_run_key
        is_stale_by_age = created_dt is not None and created_dt < cutoff_time

        reason: str | None = None
        if is_current:
            reason = None
        elif is_stale_by_age:
            reason = f"age > {max_days}d"
        elif (
            max_branch_bytes > 0
            and branch_kept_runs.get(branch, 0) > 0
            and branch_bytes.get(branch, 0) + size_bytes > max_branch_bytes
        ):
            reason = f"branch '{branch}' exceeds {max_branch_mb_label} MB budget"
        elif global_bytes + size_bytes > max_bytes:
            reason = f"repo exceeds {max_mb_label} MB budget"

        if reason is None:
            global_bytes += size_bytes
            branch_bytes[branch] = branch_bytes.get(branch, 0) + size_bytes
            branch_kept_runs[branch] = branch_kept_runs.get(branch, 0) + 1
            keep.extend(group["artifacts"])
        else:
            for artifact in group["artifacts"]:
                delete.append((artifact, reason))

    return keep, delete


def parse_paginated_json(stdout: str) -> list[dict]:
    decoder = json.JSONDecoder()
    artifacts: list[dict] = []
    idx = 0
    length = len(stdout)
    while idx < length:
        while idx < length and stdout[idx].isspace():
            idx += 1
        if idx >= length:
            break
        try:
            obj, idx = decoder.raw_decode(stdout, idx)
            artifacts.extend(obj.get("artifacts", []))
        except json.JSONDecodeError as e:
            print(f"Error parsing JSON chunk: {e}", file=sys.stderr)
            break
    return artifacts


def main() -> None:
    repo = os.environ.get("GITHUB_REPOSITORY")
    if not repo:
        print("Error: GITHUB_REPOSITORY environment variable not set.", file=sys.stderr)
        sys.exit(1)

    max_mb = _parse_int_env("MAX_ARTIFACTS_MB", 250)
    max_branch_mb = _parse_int_env("MAX_BRANCH_ARTIFACTS_MB", 25)
    max_days = _parse_int_env("MAX_ARTIFACTS_DAYS", 5)
    current_run_id = os.environ.get("GITHUB_RUN_ID") or None

    print(
        f"Checking artifacts for {repo} "
        f"(repo limit: {max_mb} MB, branch limit: {max_branch_mb} MB, max age: {max_days} days, "
        f"current run: {current_run_id or 'none'})..."
    )
    proc = subprocess.run(
        ["gh", "api", f"repos/{repo}/actions/artifacts?per_page=100", "--paginate"],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        print(f"Warning: Could not fetch artifacts: {proc.stderr.strip()}", file=sys.stderr)
        # Do not fail the workflow if GitHub API is unreachable.
        sys.exit(0)

    artifacts = parse_paginated_json(proc.stdout)
    if not artifacts:
        print("No existing artifacts found.")
        return

    active = [a for a in artifacts if not a.get("expired", False)]
    total_mb = sum(a.get("size_in_bytes", 0) for a in active) / (1024 * 1024)
    print(f"Found {len(active)} non-expired artifact(s) totaling {total_mb:.2f} MB.")

    keep, delete = select_artifacts_to_prune(
        artifacts,
        now=datetime.now(timezone.utc),
        max_bytes=max_mb * 1024 * 1024,
        max_branch_bytes=max_branch_mb * 1024 * 1024,
        max_days=max_days,
        current_run_id=current_run_id,
    )

    keep_mb = sum(a.get("size_in_bytes", 0) for a in keep) / (1024 * 1024)
    print(f"Retaining {len(keep)} artifact(s) ({keep_mb:.2f} MB within policy).")

    if not delete:
        print("All artifacts comply with storage budgets and retention limits. Nothing to prune.")
        return

    delete_mb = sum(a.get("size_in_bytes", 0) for a, _ in delete) / (1024 * 1024)
    print(f"Pruning {len(delete)} artifact(s) totaling {delete_mb:.2f} MB...")

    def delete_artifact(entry: tuple[dict, str]) -> None:
        a, reason = entry
        aid = a["id"]
        name = a.get("name", "unknown")
        run_id = (a.get("workflow_run") or {}).get("id", "?")
        size_mb = a.get("size_in_bytes", 0) / (1024 * 1024)
        res = subprocess.run(
            ["gh", "api", "-X", "DELETE", f"repos/{repo}/actions/artifacts/{aid}"],
            capture_output=True,
            text=True,
        )
        if res.returncode == 0:
            print(f"  ✓ Deleted artifact {aid} (run {run_id}, {name}, {size_mb:.2f} MB, {reason})")
        else:
            print(f"  ✗ Failed to delete artifact {aid}: {res.stderr.strip()}", file=sys.stderr)

    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as executor:
        list(executor.map(delete_artifact, delete))

    print(f"Pruning complete. Freed {delete_mb:.2f} MB.")


if __name__ == "__main__":
    main()
