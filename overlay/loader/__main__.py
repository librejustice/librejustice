"""Read one answer request from standard input and write its JSON response."""

import json
import sys

from . import answer


def main():
    try:
        payload = json.load(sys.stdin)
        if not isinstance(payload, dict) or "question" not in payload:
            raise ValueError("expected an object with a question")
        if payload.keys() - {"question", "jurisdiction", "as_of"}:
            raise ValueError("unexpected answer request field")
        reply = answer(**payload)
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 2
    json.dump(reply, sys.stdout, ensure_ascii=False)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
