import json
from pathlib import Path
import subprocess
import sys
import tempfile

script = Path(__file__).resolve().parents[1] / "scripts/check-release-versions.py"
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / "web").mkdir()
    (root / "integrations/python").mkdir(parents=True)
    (root / "VERSION").write_text("1.2.3\n")
    web = root / "web/package.json"
    lock = root / "web/package-lock.json"
    py = root / "integrations/python/pyproject.toml"
    contents = {
        web: json.dumps({"version": "1.2.3"}),
        lock: json.dumps({"version": "1.2.3", "packages": {"": {"version": "1.2.3"}}}),
        py: '[project]\nversion = "1.2.3"\n',
    }
    for path, text in contents.items():
        path.write_text(text)
    def check():
        return subprocess.run([sys.executable, "-I", str(script), str(root)], capture_output=True).returncode
    assert check() == 0, "matching metadata refused"
    for path, text in contents.items():
        path.write_text(text.replace("1.2.3", "1.2.4", 1))
        assert check() != 0, f"mismatch accepted: {path}"
        path.write_text(text)
    lock.write_text(json.dumps({"version": "1.2.3", "packages": {"": {"version": "1.2.4"}}}))
    assert check() != 0, "lock root mismatch accepted"
print("release-versions: ok")
