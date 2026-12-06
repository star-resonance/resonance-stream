"""The folder `translator-stub` starts the app on: the app starts the translator only on a stored model of a Hy-MT3 generation."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from runbook import bridge, mockfeed  # noqa: E402
from runbook.llama_stub import LlamaStub  # noqa: E402
from runbook.common import Recorder  # noqa: E402
from runbook.pipelines import translator_stub  # noqa: E402
from runbook.pipelines.translator_stub import TranslatorStub, seed_model_version  # noqa: E402

KEYS = {"current_model_version", "current_dict_version", "ignored_app_version", "ignored_model_version", "last_update_check",
        "accepted_revision", "current_dict_sha256", "current_dict_revision"}


def test_seed_writes_a_hy_model_version_into_an_empty_folder(tmp_path):
    seed_model_version(tmp_path / "data")
    saved = json.loads((tmp_path / "data" / "config" / "metadata.json").read_text(encoding="utf-8"))
    assert saved["current_model_version"] == mockfeed.MODEL_HY_VERSION
    # the app's gate: `model_speaks_hy_prompt` (crates/core/src/download.rs) is a semver major >= 2
    assert int(saved["current_model_version"].split(".")[0]) >= 2
    assert set(saved) == KEYS


def test_seed_leaves_an_existing_file_alone(tmp_path):
    path = tmp_path / "data" / "config" / "metadata.json"
    path.parent.mkdir(parents=True)
    text = '{"current_model_version": "2.1.0", "accepted_revision": 5}'
    path.write_text(text, encoding="utf-8")
    seed_model_version(tmp_path / "data")
    assert path.read_text(encoding="utf-8") == text


def test_launch_seeds_the_version_before_it_starts_the_app(tmp_path, monkeypatch):
    seen = {}

    def start_app(exe, args):
        data = Path(args[args.index("--data-dir") + 1])
        seen["metadata"] = json.loads((data / "config" / "metadata.json").read_text(encoding="utf-8"))
        seen["args"] = args
        return 1

    monkeypatch.setattr(mockfeed, "start_app", start_app)
    monkeypatch.setattr(bridge, "wait_started", lambda *a, **k: {"ok": True})
    monkeypatch.setattr(TranslatorStub, "await_commands", staticmethod(lambda events: None))
    exe = tmp_path / "local" / "resonance-stream.exe"
    exe.parent.mkdir()
    stub = TranslatorStub(Recorder("translator-stub"), exe, tmp_path)
    try:
        with LlamaStub() as llama:
            stub.launch("first", exe, llama, {"init_done": True, "use_translation": True})
    finally:
        stub._stop(tmp_path)
    assert int(seen["metadata"]["current_model_version"].split(".")[0]) >= 2
    assert "--llama-url" in seen["args"] and "--no-translator" not in seen["args"]
