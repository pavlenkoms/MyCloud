"""M5 architecture checks. Run from the repository root with Python 3.11+."""
from pathlib import Path
import json
import re
import tomllib

deps = {p["name"] for p in tomllib.loads(Path("Cargo.lock").read_text())["package"]}
assert "rusqlite" in deps
assert not any(re.search(r"postgres|mysql|aws-sdk-s3|^sqlx|^mongodb", name) for name in deps)
config = tomllib.loads(Path("config.toml.example").read_text())
assert "data" in config and not any(re.search("s3|bucket|dsn|database_url", k) for k in config)
packages = json.loads(Path("tests/package-lock.json").read_text())["packages"]
assert not any(re.search(r"node_modules/(react|vue)(/|$)", p) for p in packages)
assert not Path("web/package.json").exists()
for path in [Path("web/index.html"),Path("web/app.js")]:
    assert not re.search("воспоминани|альбом|memories|albums",path.read_text(),re.I)
for path in [Path("README.md"),*Path("docs").glob("*.md")]:
    for ref in re.findall(r"\]\(([^ )#]+)(?:#[^)]*)?\)",path.read_text()):
        if "://" not in ref and not ref.startswith("/"):
            assert (path.parent/ref).exists(),(path,ref)
print("Local SQLite, storage configuration, vanilla UI and documentation links OK")
