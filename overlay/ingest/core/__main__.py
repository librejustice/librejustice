from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Sequence

from overlay.ingest.core.runner import run_ingest


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m overlay.ingest.core",
        description="Justiça Livre manifest-driven shared overlay ingester.",
    )
    target_group = parser.add_mutually_exclusive_group(required=True)
    target_group.add_argument(
        "--manifest",
        help="Path to a YAML source manifest file.",
    )
    target_group.add_argument(
        "--source",
        help="Source ID resolving overlay/manifests/<source_id>.yaml.",
    )
    parser.add_argument(
        "--store-dir",
        default=None,
        help="Optional store directory (defaults to JL_OVERLAY_STORE_DIR or overlay/data/store).",
    )
    parser.add_argument(
        "--raw-input",
        default=None,
        help="Optional local raw input path passed directly to the resolved parser.",
    )
    parser.add_argument(
        "--batch-size",
        type=int,
        default=100,
        help="Checkpoint batch size (default: 100).",
    )
    parser.add_argument(
        "--resume",
        action="store_true",
        help="Resume ingestion from the latest saved batch checkpoint.",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(list(argv) if argv is not None else None)
    exit_code, report = run_ingest(
        manifest_path=args.manifest,
        source_id=args.source,
        store_dir=args.store_dir,
        raw_input=args.raw_input,
        batch_size=args.batch_size,
        resume=args.resume,
    )
    print(json.dumps(report, ensure_ascii=False, indent=2))
    if exit_code != 0:
        for err in report.get("errors", []):
            print(f"ERROR: {err}", file=sys.stderr)
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
