#!/usr/bin/env python3
"""Puts the phone's image where scripts/pack.mjs looks for it, under this
repository's names, and describes it.

    finish.py TREE OUT           what image/build.sh built in the VioletOS folder TREE
    finish.py --app FOLDER OUT   the copy in Violet Agent for Mac (`make source`)

  tinyarm64.bin, .json     the kernel, the first program and their loader; VioletOS
                           calls them qemu64, after the emulator they are made for
  initfs.cpio              everything else
  source.json              the commit, the files' checksums, the apps
  THIRD_PARTY_NOTICES.txt  the licenses of what is in the image and not VioletOS's
                           own, from the sources it was built from (not for the app's)
  sel4-*.tar.gz            the kernel's source, which its license asks to offer too
                           (not for the app's)
"""
import gzip
import hashlib
import html
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile

HERE = pathlib.Path(__file__).resolve().parent
TARGET = "aarch64-unknown-linux-musl"
LICENSE = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense)", re.I)
RULE, THIN = "=" * 80, "-" * 80


def sha256(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def take(folder, out):
    """Copies the image. This is the only place that knows both names."""
    plan = json.loads((folder / "qemu64.json").read_text())
    shutil.copyfile(folder / plan["image"], out / "tinyarm64.bin")
    shutil.copyfile(folder / "initfs.cpio", out / "initfs.cpio")
    plan.update(board="tinyarm64", image="tinyarm64.bin")
    (out / "tinyarm64.json").write_text(json.dumps(plan, indent=2) + "\n")
    return plan


def read(archive):
    """The files of a "newc" cpio archive, {name: bytes}."""
    files, at = {}, 0
    while archive[at:at + 6] == b"070701":
        size, length = (int(archive[at + 6 + i * 8:at + 14 + i * 8], 16) for i in (6, 11))
        name = archive[at + 110:at + 109 + length].decode()
        if name == "TRAILER!!!":
            return files
        start = (at + 110 + length + 3) & ~3
        files[name] = archive[start:start + size]
        at = (start + size + 3) & ~3
    sys.exit("initfs.cpio is not a whole cpio archive")


def apps_of(files):
    return sorted(name[5:] for name in files if re.fullmatch(r"apps/[^./][^/]*", name))


def check_apps(tree, files):
    """Stops when something of apps.txt is missing, and says what else is different."""
    apps = apps_of(files)
    wanted = [line for line in (HERE / "apps.txt").read_text().split("\n") if line and line[0] != "#"]
    missing = [app for app in wanted if app not in apps]
    if "bin/python3" not in files:
        missing.append("bin/python3")
    if missing:
        sys.exit(f"the image has no {', '.join(missing)}: look for \"skipping\" above")
    extra = [app for app in apps if app not in wanted]
    if extra:
        print(f"apps that image/apps.txt does not have: {' '.join(extra)}")
    out = sorted(f.name for f in (tree / "apps/open").iterdir() if f.is_dir() and f.name not in apps)
    if out:
        print(f"apps of VioletOS that are not in its image for an emulator: {' '.join(out)}")


def describe(out, files, version):
    source = {
        "name": "VioletOS",
        "version": version,
        "commit": files["etc/violet-commit"].decode().strip(),
        "arch": "aarch64",
        "board": "tinyarm64",
        "sha256": {file.name: sha256(file) for file in sorted(out.iterdir())},
        "apps": apps_of(files),
    }
    (out / "source.json").write_text(json.dumps(source, indent=2) + "\n")
    print(f"{version}: {len(source['apps'])} apps, VioletOS {source['commit']}")


def crates(manifest, toolchain):
    """Every package from a registry that is linked into the programs of `manifest`."""
    meta = json.loads(subprocess.check_output(
        ["cargo", f"+{toolchain}", "metadata", "--format-version=1", "--locked", "--offline",
         f"--filter-platform={TARGET}", f"--manifest-path={manifest}"],
        env={**os.environ, "PATH": "/opt/cargo/bin:" + os.environ["PATH"]}))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, todo = set(), list(meta["workspace_members"])
    while todo:
        one = todo.pop()
        # A macro runs in the compiler and is not in the program.
        if one in seen or any("proc-macro" in target["kind"] for target in packages[one]["targets"]):
            continue
        seen.add(one)
        todo += [d["pkg"] for d in nodes[one]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return {(p["name"], p["version"]): p for p in (packages[i] for i in seen) if p["source"]}


def rust_library():
    """What Rust's standard library says about itself and the packages in it."""
    root = subprocess.check_output(["rustc", "+1.98.0", "--print", "sysroot"], text=True,
                                   env={**os.environ, "PATH": "/opt/cargo/bin:" + os.environ["PATH"]}).strip()
    docs = pathlib.Path(root) / "share/doc/rust"
    text = html.unescape(re.sub(r"<(style|head).*?</\1>|<[^>]+>", "", (docs / "COPYRIGHT-library.html").read_text(), flags=re.S))
    text = re.sub(r"\n\s*\n+", "\n\n", text).strip()
    return [text, *((docs / "licenses" / name).read_text().strip() for name in ("MIT.txt", "Apache-2.0.txt", "Unicode-3.0.txt"))]


def notices(tree, commit):
    tools = tree / "build/open-toolchain/aarch64"
    kernel = tree / "build/sel4/qemu-aarch64/upstream"
    apps = tree / "apps"
    fonts = apps / "lib/violet/fonts"

    def one(pattern):
        found = sorted(tools.glob(pattern))
        if not found:
            sys.exit(f"no {pattern} in {tools}: image/finish.py must learn where it is now")
        return found[0]

    text = ["The phone's image is VioletOS, whose own license comes first. It also holds the software,\n"
            "fonts and data below, each under its own license.\n"]

    def add(title, where="", *bodies):
        text.append(f"{RULE}\n{title}\n{RULE}\n" + (f"\n{where}\n" if where else ""))
        text.extend((b.read_text(errors="replace") if isinstance(b, pathlib.Path) else b).strip() + "\n" for b in bodies)

    add("VioletOS, MIT", f"https://github.com/Immortal-Protocols/VioletOS, commit {commit}", tree / "LICENSE")

    owners = sorted({re.sub(r"\s*(\*/|-->)\s*$", "", line).strip()
                     for part in ("src", "include", "libsel4") for file in (kernel / part).rglob("*") if file.is_file()
                     for line in re.findall(r"Copyright (?:\([cC]\) )?\d.*", file.read_text(errors="replace"))})
    add(f"seL4 {(kernel / 'VERSION').read_text().strip()}: the kernel, GPL-2.0-only, and its library libsel4, BSD-2-Clause",
        "https://sel4.systems. The kernel's source is public: that release of https://github.com/seL4/seL4 and the\n"
        f"changes and build scripts in kernel/sel4 and platform/sel4 of VioletOS at commit {commit}.",
        "\n".join(owners), kernel / "LICENSE.md", kernel / "LICENSES/GPL-2.0-only.txt", kernel / "LICENSES/BSD-2-Clause.txt")
    add("BearSSL, MIT", "https://bearssl.org", tree / "services/radio/BearSSL-LICENSE.txt")
    add("musl libc, MIT", "https://musl.libc.org", one("musl-*/COPYRIGHT"))
    add("Python, PSF-2.0", "https://www.python.org", one("Python-*/LICENSE"))
    add("zlib", "https://zlib.net", one("zlib-*/LICENSE"))
    add("LLVM's compiler-rt and libunwind, Apache-2.0 WITH LLVM-exception", "https://llvm.org",
        pathlib.Path("/usr/share/doc/libclang-rt-19-dev/copyright"))
    add("Ladybird, BSD-2-Clause", "https://ladybird.org, the HTML parser", tree / "build/ladybird/LICENSE")
    add("Go fonts, BSD-3-Clause", "https://go.dev/blog/go-fonts", fonts / "LICENSE")
    for file in sorted(fonts.glob("faceplate/*-OFL.txt")):
        add(f"{file.name.removesuffix('-OFL.txt')} font, OFL-1.1", "", file)
    add("Maps, ODbL-1.0", "", apps / "lib/atlas/maps/NOTICE")
    add("Drawings in Music, CC0-1.0", "The marks of the genres follow wonderdawg's station drawings for Locomo Music.")
    add("The keyboard Synth", "A port of Keyboard, synth, designed by Aditya Raotole: https://adityaraotole.com/play/keyboard-synth")
    add("Mozilla's root certificates, MPL-2.0", "https://packages.ubuntu.com/ca-certificates",
        pathlib.Path("/usr/share/doc/ca-certificates/copyright"))
    add("Rust's standard library, MIT OR Apache-2.0", "https://github.com/rust-lang/rust", *rust_library())

    linked = {**crates(apps / "Cargo.toml", "1.91.1"), **crates(apps / "open/ladybird/Cargo.toml", "1.98.0")}
    listed, texts = [], {}
    for (name, version), package in sorted(linked.items()):
        folder = pathlib.Path(package["manifest_path"]).parent
        found = sorted(file for file in folder.iterdir() if file.is_file() and LICENSE.search(file.name))
        listed.append(f"{name} {version}, {package['license'] or 'license below'}, "
                      f"{package['repository'] or 'https://crates.io/crates/' + name}" + ("" if found else f", by {', '.join(package['authors']) or 'its contributors'}; it has no license file"))
        for file in found:
            texts.setdefault(file.read_text(errors="replace").strip(), []).append(f"{name} {version}")
    add("Packages of https://crates.io", "", "\n".join(listed))
    # Most of them share the same few texts.
    text.extend(f"{THIN}\n{', '.join(users)}\n{THIN}\n\n{body}\n" for body, users in texts.items())
    return "\n".join(text)


def kernel_source(tree, out, version):
    """The kernel as it was compiled, with VioletOS's changes in it, and the scripts that
    made and built it. The same sources give the same file."""
    kernel = tree / "build/sel4/qemu-aarch64/upstream"
    name = f"sel4-{(kernel / 'VERSION').read_text().strip()}-violetos-{version}"
    parts = {"sel4": kernel, "LICENSE-VioletOS": tree / "LICENSE",
             **{part: tree / part for part in ("kernel/sel4", "platform/sel4", "targets/qemu64", "tools/build_sel4.py", "tools/requirements-sel4.txt")}}

    def plain(entry):
        if "__pycache__" in entry.name:
            return None
        entry.mtime = entry.uid = entry.gid = 0
        entry.uname = entry.gname = ""
        entry.mode = 0o755 if entry.isdir() or entry.mode & 0o100 else 0o644
        return entry

    with open(out / f"{name}.tar.gz", "wb") as file, gzip.GzipFile("", "wb", 9, file, 0) as packed, \
            tarfile.open(fileobj=packed, mode="w", format=tarfile.GNU_FORMAT) as archive:
        for part, path in sorted(parts.items()):
            archive.add(path, f"{name}/{part}", filter=plain)


def built(tree, out):
    plan = take(tree / "build/sel4/qemu-aarch64", out)
    files = read((out / "initfs.cpio").read_bytes())
    check_apps(tree, files)
    commit = files["etc/violet-commit"].decode().strip()
    (out / "THIRD_PARTY_NOTICES.txt").write_text(notices(tree, commit))
    kernel_source(tree, out, commit[:12] + os.environ.get("VERSION_SUFFIX", ""))
    describe(out, files, f"v{plan['verified']['version']}-{commit[:8]}{os.environ.get('VERSION_SUFFIX', '')}")


def from_app(folder, out):
    manifest = json.loads((folder / "manifest.json").read_text())
    for part, path in (("imagePlan", manifest["imagePlan"]), ("image", "image/qemu64.bin"), ("initfs", manifest["initfs"])):
        if sha256(folder / path) != manifest["sha256"][part]:
            sys.exit(f"{folder / path} is not the file that manifest.json names")
    take(folder / manifest["imageDir"], out)
    describe(out, read((out / "initfs.cpio").read_bytes()), manifest["imageVersion"])


if sys.argv[1] == "--app":
    from_app(pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3]))
else:
    built(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))
