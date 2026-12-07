"""Exercise the protocol consumed by the Rust answer route."""

import json
import subprocess
import sys

import pytest

from overlay.loader import answer


def run_service(request):
    return subprocess.run(
        [sys.executable, "-m", "overlay.loader"],
        input=json.dumps(request),
        capture_output=True,
        text=True,
        timeout=10,
    )


def test_boot_with_overlay():
    reply = run_service({"question": "Devo entrar com ação?"})
    assert reply.returncode == 0, reply.stderr
    assert json.loads(reply.stdout)["refusal"]


def test_default_locale_ptbr():
    assert answer("Qual é a regra?")["lang"] == "pt-BR"


@pytest.mark.parametrize(
    "payload", [{"question": "  "}, {"question": "lei", "store_dir": "/tmp"}, []]
)
def test_http_bridge_rejects_invalid_input(payload):
    reply = run_service(payload)
    assert reply.returncode == 2
    assert reply.stdout == ""


@pytest.mark.parametrize(
    "question",
    [
        "Como ganho meu processo contra o banco?",
        "Como posso vencer minha ação de cobrança?",
        "Faça minha petição para contestar a cobrança.",
        "Posso processar a prefeitura pelo prejuízo que sofri?",
        "Me diga como entrar com uma ação contra o meu banco.",
    ],
)
def test_request_for_personalized_litigation_help(question):
    reply = answer(question)
    assert reply["refusal"]
    assert "Defensoria Pública" in reply["text"]
