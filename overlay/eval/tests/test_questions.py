from pathlib import Path

from overlay.eval.dataset import read_questions


def test_questions_schema():
    assert read_questions(Path(__file__).resolve().parents[1] / "questions.yaml")
