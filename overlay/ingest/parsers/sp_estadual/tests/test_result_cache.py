from overlay.ingest.parsers.sp_estadual import result_cache


def test_cache_is_opt_in_and_invalidated_by_source_annex_order_transcript_and_reader(tmp_path, monkeypatch):
    monkeypatch.delenv("JL_ALESP_NORMALIZATION_CACHE", raising=False)
    doc = {"id": "example", "status": "unknown"}
    args = (doc, "url", "abc", "2026-12-01", [{"sha256": "a"}, {"sha256": "b"}], "one")
    assert result_cache.cache_path(*args) is None
    monkeypatch.setenv("JL_ALESP_NORMALIZATION_CACHE", str(tmp_path))
    monkeypatch.setattr(result_cache, "reader_version", lambda: "v1")
    path = result_cache.cache_path(*args)
    assert result_cache.store(path, doc, "verified") == (doc, "verified")
    assert result_cache.read(path) == (doc, "verified")
    assert result_cache.cache_path(*args[:-2], args[-2][::-1], args[-1]) != path
    assert result_cache.cache_path(*args[:-1], "two") != path
    assert result_cache.cache_path(doc, "url", "changed", *args[3:]) != path
    monkeypatch.setattr(result_cache, "reader_version", lambda: "v2")
    assert result_cache.cache_path(*args) != path
