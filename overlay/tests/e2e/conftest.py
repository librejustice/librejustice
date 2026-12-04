"""Shared pytest fixtures and offline isolation guards for E2E tests."""

from __future__ import annotations

import socket
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any

import pytest

FIXED_NOW = "2026-12-02T00:00:00Z"
_LOCAL_HOSTS = frozenset({"127.0.0.1", "::1", "localhost"})


def pytest_configure(config: pytest.Config) -> None:
    config.addinivalue_line(
        "markers",
        "allow_local_socket: allow loopback (127.0.0.1 / ::1 / localhost) socket/HTTP connections in this test.",
    )


@pytest.fixture(scope="session")
def repo_root() -> Path:
    root = Path(__file__).resolve().parents[3]
    assert (root / "overlay").is_dir(), f"Expected overlay directory under {root}"
    return root


@pytest.fixture(scope="session")
def overlay_root(repo_root: Path) -> Path:
    return repo_root / "overlay"


@pytest.fixture(scope="session")
def fixtures_root(overlay_root: Path) -> Path:
    return overlay_root / "fixtures"


@pytest.fixture(scope="session")
def contracts_root(overlay_root: Path) -> Path:
    return overlay_root / "contracts"


@pytest.fixture
def isolated_store_dir(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    store_dir = tmp_path / "store"
    store_dir.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv("JL_OVERLAY_STORE_DIR", str(store_dir))
    return store_dir


@pytest.fixture
def isolated_state_dir(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    state_dir = tmp_path / "state"
    state_dir.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv("LIBREJUSTICE_STATE_DIR", str(state_dir))
    return state_dir


def _extract_host(address: Any) -> str | None:
    if isinstance(address, tuple) and address:
        host = address[0]
        if isinstance(host, bytes):
            return host.decode("utf-8", errors="ignore")
        return str(host)
    if isinstance(address, str):
        return address
    return None


@pytest.fixture(autouse=True)
def offline_env(
    request: pytest.FixtureRequest,
    tmp_path: Path,
    monkeypatch: pytest.MonkeyPatch,
    isolated_store_dir: Path,
    isolated_state_dir: Path,
) -> dict[str, str]:
    """Isolate clock, cache, store, and state dirs and block outbound network sockets."""
    cache_dir = tmp_path / "cache"
    cache_dir.mkdir(parents=True, exist_ok=True)

    env_overrides = {
        "JL_FIXED_NOW": FIXED_NOW,
        "JL_CACHE_DIR": str(cache_dir),
        "JL_OVERLAY_STORE_DIR": str(isolated_store_dir),
        "LIBREJUSTICE_STATE_DIR": str(isolated_state_dir),
        "UV_OFFLINE": "1",
    }
    for key, val in env_overrides.items():
        monkeypatch.setenv(key, val)

    allow_local = request.node.get_closest_marker("allow_local_socket") is not None
    af_unix = getattr(socket, "AF_UNIX", None)

    orig_connect = socket.socket.connect
    orig_connect_ex = socket.socket.connect_ex
    orig_create_connection = socket.create_connection
    orig_urlopen = urllib.request.urlopen

    def _is_permitted_socket(sock: socket.socket, address: Any) -> bool:
        if af_unix is not None and sock.family == af_unix:
            return True
        if allow_local:
            host = _extract_host(address)
            if host in _LOCAL_HOSTS:
                return True
        return False

    def _guarded_connect(self: socket.socket, address: Any) -> Any:
        if not _is_permitted_socket(self, address):
            raise AssertionError(f"Offline test blocked outbound socket.connect to {address!r}")
        return orig_connect(self, address)

    def _guarded_connect_ex(self: socket.socket, address: Any) -> int:
        if not _is_permitted_socket(self, address):
            raise AssertionError(f"Offline test blocked outbound socket.connect_ex to {address!r}")
        return orig_connect_ex(self, address)

    def _guarded_create_connection(
        address: tuple[str, int],
        timeout: float | None = socket._GLOBAL_DEFAULT_TIMEOUT,  # type: ignore[attr-defined]
        source_address: tuple[str, int] | None = None,
        **kwargs: Any,
    ) -> socket.socket:
        host = _extract_host(address)
        if not (allow_local and host in _LOCAL_HOSTS):
            raise AssertionError(
                f"Offline test blocked outbound socket.create_connection to {address!r}"
            )
        return orig_create_connection(
            address, timeout=timeout, source_address=source_address, **kwargs
        )

    def _guarded_urlopen(url: Any, *args: Any, **kwargs: Any) -> Any:
        url_str = url.full_url if isinstance(url, urllib.request.Request) else str(url)
        parsed = urllib.parse.urlparse(url_str)
        if allow_local and parsed.hostname in _LOCAL_HOSTS:
            return orig_urlopen(url, *args, **kwargs)
        raise AssertionError(f"Offline test blocked outbound urllib.request.urlopen to {url_str!r}")

    monkeypatch.setattr(socket.socket, "connect", _guarded_connect)
    monkeypatch.setattr(socket.socket, "connect_ex", _guarded_connect_ex)
    monkeypatch.setattr(socket, "create_connection", _guarded_create_connection)
    monkeypatch.setattr(urllib.request, "urlopen", _guarded_urlopen)

    return env_overrides
