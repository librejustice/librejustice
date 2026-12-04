"""Run the overlay citations gate against the active store."""
from overlay.eval.runner import run

if __name__ == "__main__":
    raise SystemExit(run(citations_only=True))
