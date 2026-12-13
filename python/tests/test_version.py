from kicad_adapter import version


def test_engine_build_is_read_from_the_engines_version_string():
    assert version.engine_build("0.1.0 build 7") == "7"
    assert version.engine_build("0.1.0 build dev") == "dev"
    assert version.engine_build("0.1.0") == "?"


def test_line_shows_both_builds_and_flags_a_wrong_engine(monkeypatch):
    monkeypatch.setattr(version, "UI_BUILD", "5")
    monkeypatch.setattr(version, "ENGINE_BUILD", "3")
    ok = version.line("0.1.0 build 3")
    assert "Interface build 5" in ok and "Engine build 3" in ok and "WRONG" not in ok
    assert "WRONG ENGINE: expected build 3" in version.line("0.1.0 build 2")


def test_the_real_engine_reports_a_build():
    import pcb_optimizer as po

    assert " build " in po.engine_version()["engine_version"]
