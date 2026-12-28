"""Build a native Windows ZIP or run integration tests with verified E5 assets."""

import argparse
import ctypes
import hashlib
import os
import struct
import subprocess
import sys
import tempfile
import tomllib
import zipfile
from pathlib import Path

# PE machine type, ONNX Runtime CPU distribution and publisher's ZIP digest.
TARGETS = {
    "aarch64-pc-windows-msvc": (
        0xAA64, "arm64", "47dc80aa39da792271af10be5993919536a4dab0965ec1e6043ef37f1df7a693",
    ),
    "x86_64-pc-windows-msvc": (
        0x8664, "x64", "d2319fddfb6ea4db99ccc4b60c85c517bcd855721f5daa6a06d40d7cb2ee2357",
    ),
}


def native_target():
    version = subprocess.check_output(["rustc", "-vV"], text=True)
    host = next(line.split()[1] for line in version.splitlines() if line.startswith("host:"))
    # Check the OS, even when Python itself runs through x64 emulation.
    process, native = ctypes.c_ushort(), ctypes.c_ushort()
    if not ctypes.windll.kernel32.IsWow64Process2(
        ctypes.c_void_p(-1), ctypes.byref(process), ctypes.byref(native)
    ):
        raise ctypes.WinError()
    if host not in TARGETS or TARGETS[host][0] != native.value:
        sys.exit(f"Expected native MSVC Rust for Windows {native.value:#x}, got {host}")
    return host


def check_machine(path, host):
    with path.open("rb") as file:
        file.seek(0x3C)
        file.seek(struct.unpack("<I", file.read(4))[0])
        signature, machine = struct.unpack("<4sH", file.read(6))
    if signature != b"PE\0\0" or machine != TARGETS[host][0]:
        sys.exit(f"Expected {host} PE file: {path} (machine {machine:#x})")


def sha256(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def package(host, work):
    subprocess.run([
        "cargo", "build", "--locked", "--release", "--features", "e5",
        "--target-dir", "target", "--bin", "palimpsest",
    ], check=True)
    metadata = subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--features", "e5", "--filter-platform", host,
    ])
    notice = work / "NOTICE"
    notice.write_bytes(subprocess.check_output([sys.executable, "scripts/notices.py"], input=metadata))
    version = tomllib.loads(Path("Cargo.toml").read_text("utf-8"))["package"]["version"]
    if f"palimpsest {version} (AGPL-3.0-only)" not in notice.read_text("utf-8").splitlines():
        sys.exit("Missing project notice")

    archive = work / f"palimpsest-v{version}-{host}.zip"
    files = [Path("LICENSE"), notice, Path("target/release/palimpsest.exe")]
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as output:
        for path in files:
            output.write(path, path.name)
    extracted = work / "native build 東京"
    with zipfile.ZipFile(archive) as source:
        if source.namelist() != [path.name for path in files]:
            sys.exit("Unexpected archive contents")
        source.extractall(extracted)
    for path in files:
        if sha256(extracted / path.name) != sha256(path):
            sys.exit(f"Checksum mismatch: {path.name}")
    binary = extracted / "palimpsest.exe"
    check_machine(binary, host)
    if subprocess.check_output([binary, "--version"]).strip() != f"palimpsest {version}".encode():
        sys.exit("Unexpected archive version")
    if subprocess.check_output([binary, "skill"]) != Path("skills/palimpsest/SKILL.md").read_bytes():
        sys.exit("Unexpected bundled skill")
    cli = [binary, "--store", extracted / "store"]
    subprocess.run([*cli, "init"], check=True)
    subprocess.run([*cli, "reindex", "--hashed"], check=True)

    digest = sha256(archive)
    destination = Path("target/archives")
    destination.mkdir(exist_ok=True)
    final = archive.replace(destination / archive.name)
    final.with_suffix(".zip.sha256").write_text(
        f"{digest}  {archive.name}\n", encoding="ascii", newline="\n"
    )


def download(work, url, expected):
    path = work / url.rsplit("/", 1)[1]
    subprocess.run([
        "curl.exe", "--fail", "--location", "--proto", "=https", "--retry", "3",
        "--silent", "--show-error", "--output", path.name, url,
    ], cwd=work, check=True)
    if sha256(path) != expected:
        sys.exit(f"Checksum mismatch: {path.name}")
    return path


def test_e5(host, work):
    revision = "614241f622f53c4eeff9890bdc4f31cfecc418b3"
    base = f"https://huggingface.co/intfloat/multilingual-e5-small/resolve/{revision}"
    model = download(work, f"{base}/onnx/model.onnx",
                     "ca456c06b3a9505ddfd9131408916dd79290368331e7d76bb621f1cba6bc8665")
    tokenizer = download(work, f"{base}/tokenizer.json",
                         "0b44a9d7b51c3c62626640cda0e2c2f70fdacdc25bbbd68038369d14ebdf4c39")
    _, arch, digest = TARGETS[host]
    runtime = f"onnxruntime-win-{arch}-1.24.4"
    url = f"https://github.com/microsoft/onnxruntime/releases/download/v1.24.4/{runtime}.zip"
    with zipfile.ZipFile(download(work, url, digest)) as source:
        source.extractall(work)
    dll = work / runtime / "lib/onnxruntime.dll"
    check_machine(dll, host)
    env = dict(os.environ, E5_MODEL=str(model), E5_TOKENIZER=str(tokenizer), E5_RUNTIME=str(dll))
    subprocess.run([
        "cargo", "test", "--locked", "--features", "e5", "--test", "e5",
        "--test", "reuse", "--", "--ignored",
    ], env=env, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["package", "e5"])
    args = parser.parse_args()
    target = native_target()
    Path("target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir="target", prefix="Windows CI 東京 ") as directory:
        work = Path(directory).resolve()
        if args.command == "package":
            package(target, work)
        else:
            test_e5(target, work)
