"""Download the checked Maven Central jars into a scratch working directory."""
import hashlib
from pathlib import Path
from urllib.request import urlopen

jars = Path("jars")
jars.mkdir(exist_ok=True)
manifest = Path(__file__).with_name("java-jars.sha256")
for line in manifest.read_text().splitlines():
    expected, group, artifact, version = line.split()
    name = f"{artifact}-{version}.jar"
    path = jars / name
    if not path.exists():
        base = "https://repo.maven.apache.org/maven2"
        url = f"{base}/{group.replace('.', '/')}/{artifact}/{version}/{name}"
        with urlopen(url, timeout=30) as response:
            data = response.read()
        if hashlib.sha256(data).hexdigest() != expected:
            raise ValueError(f"checksum mismatch for {url}")
        path.write_bytes(data)
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        raise ValueError(f"checksum mismatch for {path}")
