"""Run the safety gate or evaluate a named subset of recorded questions."""
import argparse
from pathlib import Path

from overlay.eval.runner import run

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--questions", type=Path, help="Evaluate this subset instead of the release benchmark")
    raise SystemExit(run(questions_path=parser.parse_args().questions))
