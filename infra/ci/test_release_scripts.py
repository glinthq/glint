#!/usr/bin/env python3
"""The release scripts, and the licences a release carries.

    python3 infra/ci/test_release_scripts.py

A job that builds Glint gets no release key: with GLINT_RELEASE_UNSIGNED=1 a script builds, stamps,
packs and makes the installer or the disk image, compiles in the public key it is given, and leaves
the signing to release.yml's hosted job. cargo, glint-release and macOS's tools are stand-ins, so
nothing is compiled. release-windows.ps1 is read as text: there is no PowerShell on the Mac.
"""

import json
import platform
import re
import subprocess
import tarfile
import unittest
from pathlib import Path

import workflows
from workflows import ROOT

KEY = "AbCdEfGhIjKlMnOpQrStUvWxYz0123456789+/AbCdE="
NEXT_KEY = KEY.swapcase()
UNSIGNED = {"GLINT_RELEASE_UNSIGNED": "1", "GLINT_UPDATE_PUBLIC_KEY": KEY}
VERSION = "9.8.7"
# What stands beside the program in every release: Glint's own licence, what Glint includes from
# others, and their licences. Each of those asks to be passed on with the program.
LICENCES = ["LICENSE", "NOTICE", "THIRD-PARTY-LICENSES.md"]

# Each script this system can run, for release-macos.sh asks macOS's own PlistBuddy: the names of its
# files, where the program and the licences are in the archive, and how many builds the program joins.
SCRIPTS = {"release-linux.sh": (f"Glint-{VERSION}-linux-x86_64", "bin/glint", "", 1),
           "release-macos.sh": (f"Glint-{VERSION}-macos-universal", "Contents/MacOS/Glint", "Contents/Resources/", 2)}
if platform.system() != "Darwin":
    del SCRIPTS["release-macos.sh"]

STAND_INS = {
    # Writes down each build with the public key and the flags it got. A program that is there is up to
    # date. STUB_PROGRAM and STUB_SYMBOLS are what a dependency's code left in it.
    "cargo": r"""
[ "$1" = pkgid ] && { echo "path+file:///glint/crates/glint-app#glint-app@$STUB_VERSION"; exit; }
rust=$(printf %s "$CARGO_ENCODED_RUSTFLAGS" | tr '\037' ' ')
echo "$*|$GLINT_UPDATE_PUBLIC_KEY|$rust|$CFLAGS" >>"$STUB_FOLDER/builds"
out="$CARGO_TARGET_DIR/$(printf '%s\n' "$@" | sed -n '/--target/{n;p;}')/release"
mkdir -p "$out"
case "$*" in
  *"--bin glint-release"*) cp "$STUB_FOLDER/bin/glint-release" "$out/" ;;
  *"--bin Glint"*)
    [ -e "$out/Glint" ] && exit
    printf 'program %s\nsymbols %s\n' "$STUB_PROGRAM" "$STUB_SYMBOLS" >"$out/Glint"
    # On macOS rustc writes the debug info beside the executable, into deps/, and cargo links it there.
    if [ "${CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO:-}" = packed ]; then
      mkdir -p "$out/deps/Glint-0123.dSYM/Contents/Resources/DWARF"
      grep symbols "$out/Glint" >"$out/deps/Glint-0123.dSYM/Contents/Resources/DWARF/Glint"
      grep program "$out/Glint" >"$out/stripped" && mv "$out/stripped" "$out/Glint"
      ln -sfn deps/Glint-0123.dSYM "$out/Glint.dSYM"
    fi ;;
esac
""",
    "glint-release": r"""
echo "$*" >>"$STUB_FOLDER/tool"
case "$1" in
  platform) echo linux-x86_64 ;;
  pack) COPYFILE_DISABLE=1 tar -czf "$3" -C "$2" . ;;
  public-key) cat "$2" ;;
  publish) touch "$(printf '%s\n' "$@" | sed -n '/--manifest/{n;p;}')" ;;
esac
""",
    "uname": 'case "$1" in -s) echo "$STUB_SYSTEM" ;; *) echo x86_64 ;; esac',
    # Without an <out> it changes the <in>, as the real one does.
    "objcopy": r"""
case "$1" in
  --only-keep-debug) grep symbols "$2" >"$3" ;;
  --strip-all) in=$3; grep program "$in" >"$in.stripped"; mv "$in.stripped" "${4:-$in}" ;;
esac
""",
    "rustup": "", "codesign": "",
    "lipo": 'if [ "$1" = -create ]; then out=$3; shift 3; cat "$@" >"$out"; else echo "x86_64 arm64"; fi',
    "otool": 'case "$*" in *" -l "*) echo "    minos $STUB_MACOS" ;; *) echo /usr/lib/libSystem.B.dylib ;; esac',
    "hdiutil": 'for last; do :; done; echo dmg >"$last"',
}


class Scripts(unittest.TestCase):
    def machine(self):
        """A machine whose home is behind a link, as the Mac runner's /var/glint-ci is."""
        machine = workflows.Machine(self)
        for name, script in STAND_INS.items():
            machine.program(name, script)
        (machine.folder / "link").symlink_to(machine.home)
        return machine

    def release(self, machine, script, **env):
        plist = (ROOT / "crates" / "glint-app" / "bundle" / "Info.plist").read_text()
        return machine.run({"run": f"scripts/{script}"}, cwd=ROOT, **{
            "HOME": str(machine.folder / "link"), "CARGO_TARGET_DIR": str(machine.folder / "target"),
            "GLINT_DIST": str(machine.folder / "dist"), "GLINT_UPDATE_URL": "https://dl.example.invalid/latest.json",
            "STUB_FOLDER": str(machine.folder), "STUB_VERSION": VERSION, "STUB_PROGRAM": "", "STUB_SYMBOLS": "",
            "STUB_SYSTEM": "Linux" if script == "release-linux.sh" else "Darwin",
            "STUB_MACOS": re.search(r"LSMinimumSystemVersion</key>\s*<string>([\d.]+)", plist)[1], **env})

    def builds(self, machine):
        """The builds of Glint itself: their public key, rustc's flags and the C compiler's."""
        return [build.split("|")[1:] for build in machine.lines("builds") if "-p glint-app" in build]

    def files(self, archive):
        with tarfile.open(archive) as archive:
            return {file.name.removeprefix("./"): archive.extractfile(file).read() for file in archive if file.isfile()}

    def test_an_unsigned_release(self):
        for script, (name, program, folder, halves) in SCRIPTS.items():
            with self.subTest(script=script):
                machine = self.machine()
                # The second time the program is up to date. Stripped in place, it had no debug info
                # left then, and the symbols of 0.9.2 were empty.
                for _ in range(2):
                    run = self.release(machine, script, **UNSIGNED)
                    self.assertEqual(run.returncode, 0, run.stdout + run.stderr)
                # No feed: the hosted job writes it, and no key was asked for.
                packed = {f"{name}.tar.gz", f"{name}-symbols.tar.gz"}
                self.assertEqual({path.name for path in (machine.folder / "dist").iterdir()},
                                 packed | ({f"Glint-{VERSION}.dmg"} if halves == 2 else set()))
                self.assertLessEqual({call.split()[0] for call in machine.lines("tool")}, {"platform", "stamp", "pack"})
                files, symbols = [self.files(machine.folder / "dist" / archive) for archive in sorted(packed, key=len)]
                self.assertEqual(files[program], b"program \n" * halves)
                for licence in LICENCES:
                    self.assertEqual(files[folder + licence], (ROOT / licence).read_bytes())
                self.assertEqual([*symbols.values()], [b"symbols \n" * halves])
                # Nobody's folders are in the program. rustc names std's sources from the toolchain's real
                # folder, which a remap of a path behind a link missed (the release of 0.4.2).
                neutral = {ROOT: "/glint", machine.folder / "target": "/target"}
                for home in (machine.home, machine.folder / "link"):
                    neutral |= {home / ".cargo": "/cargo", home / ".rustup": "/rustup"}
                self.assertEqual(len(self.builds(machine)), 2 * halves)
                for key, rust, c in self.builds(machine):
                    self.assertEqual(key, KEY)
                    self.assertLessEqual({f"--remap-path-prefix={path}={to}" for path, to in neutral.items()},
                                         set(rust.split()))
                    self.assertLessEqual({f"-ffile-prefix-map={path}={to}" for path, to in neutral.items()
                                          if to != "/rustup"}, set(c.split()))

    def test_the_home_check_fires(self):
        # On the Mac `strings | grep -q` never fired under pipefail: grep's early exit killed strings.
        for script in SCRIPTS:
            for folder, where, says in [("home", "STUB_PROGRAM", "the executable names"),
                                        ("link", "STUB_PROGRAM", "the executable names"),
                                        ("home", "STUB_SYMBOLS", "the symbols name"),
                                        ("link", "STUB_SYMBOLS", "the symbols name")]:
                with self.subTest(script=script, folder=folder, where=where):
                    machine = self.machine()
                    home = machine.folder / folder
                    run = self.release(machine, script, **UNSIGNED, **{where: f"{home}/.rustup/library/std/src/lib.rs"})
                    self.assertNotEqual(run.returncode, 0, run.stdout)
                    self.assertIn(f"{says} {home}:", run.stderr)
                    self.assertFalse((machine.folder / "dist").exists(), "nothing is packed")

    def test_which_key_a_release_needs(self):
        for script in SCRIPTS:
            for env, has_the_key, carries, says in [
                # Refused before anything of Glint is built: it could never update itself.
                ({"GLINT_RELEASE_UNSIGNED": "1"}, False, None, "needs GLINT_UPDATE_PUBLIC_KEY"),
                ({**UNSIGNED, "GLINT_UPDATE_PUBLIC_KEY": KEY[1:]}, False, None, "needs GLINT_UPDATE_PUBLIC_KEY"),
                ({}, False, None, "There is no release key"),
                ({}, True, KEY, ""),
                # While the key changes, a build carries the next one and is signed with the current one.
                ({"GLINT_NEXT_PUBLIC_KEY": NEXT_KEY}, True, NEXT_KEY, ""),
                ({"GLINT_NEXT_PUBLIC_KEY": KEY[1:]}, True, None, "GLINT_NEXT_PUBLIC_KEY is not a public key"),
            ]:
                with self.subTest(script=script, env=env, has_the_key=has_the_key):
                    machine = self.machine()
                    file = machine.home / ".config" / "glint-release" / "release.key"
                    if has_the_key:
                        file.parent.mkdir(parents=True)
                        file.write_text(KEY)
                    run = self.release(machine, script, **env)
                    self.assertEqual(run.returncode == 0, carries is not None, run.stdout + run.stderr)
                    self.assertIn(says, run.stderr)
                    self.assertEqual({key for key, *_ in self.builds(machine)}, {carries} - {None})
                    calls = "\n".join(machine.lines("tool"))
                    signs = rf"\npublish --key \S+/release\.key .*\nverify --public-key {re.escape(KEY)} "
                    self.assertEqual(re.search(signs, calls) is not None, carries is not None, calls)

    def test_the_windows_script_by_its_text(self):
        text = (ROOT / "scripts" / "release-windows.ps1").read_text()
        for pattern in [
            # The key is read only when the build is signed, and the feed is written only then.
            r"if \(\$unsigned\)[\s\S]*GLINT_UPDATE_PUBLIC_KEY[\s\S]*\^\[A-Za-z0-9\+/\]\{43\}=\$"
            r"[\s\S]*if \(-not \$unsigned\)[\s\S]*public-key \$key",
            r"'glint-release pack'[\s\S]*if \(\$unsigned\)[\s\S]*exit 0[\s\S]*'publish'",
            # A build folder outside the checkout (CARGO_TARGET_DIR) gets its own remap.
            r"\[IO\.Path\]::IsPathRooted\(\$target\)[\s\S]*\"--remap-path-prefix=\$targetFull=C:\\target\"",
            # The archive and the installer hold the app's folder as it is when it is packed.
            r"New-Item -ItemType Directory -Force \$app[\s\S]*\nCopy-Item " + repr(LICENCES)[1:-1]
            + r" \$app\n[\s\S]*& \$tool pack \$app \$archive",
        ]:
            self.assertRegex(text, pattern)


class Licences(unittest.TestCase):
    """THIRD-PARTY-LICENSES.md also holds, word for word, the licences of what comes from others
    without a crate that names them: scripts/third-party-licenses.sh puts them there."""

    @classmethod
    def setUpClass(cls):
        cls.text = (ROOT / "THIRD-PARTY-LICENSES.md").read_text(encoding="utf-8")
        metadata = subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked"],
                                  cwd=ROOT, capture_output=True, text=True, check=True).stdout
        # The folder of each crate in Cargo.lock, by how the file names the crate.
        cls.crates = {f"{package['name']} {package['version']}": Path(package["manifest_path"]).parent
                      for package in json.loads(metadata)["packages"]}

    def test_licences_without_a_crate_are_there(self):
        # The interface's icons come with a crate whose own licence is another one.
        [icons] = [folder for name, folder in self.crates.items() if name.startswith("gpui-kit-assets ")]
        kept = [ROOT / "assets/fonts/OFL.txt", ROOT / "crates/glint-syntax/queries/julia/LICENSE",
                *(ROOT / "assets/licences").iterdir(),
                *(ROOT / "crates/glint-ui/assets/file-types").glob("LICENSE-*"), icons / "LICENSE-LUCIDE"]
        self.assertEqual(len(kept), 13)
        licences = {path.name: path.read_text(encoding="utf-8") for path in kept}
        ported = (ROOT / "crates/glint-agent/src/handoff.rs").read_text(encoding="utf-8").splitlines()
        licences["handoff.rs"] = "\n".join(
            line[3:] for line in ported[ported.index("// MIT License"):ported.index("// SOFTWARE.") + 1])
        for name, licence in licences.items():
            with self.subTest(licence=name):
                self.assertGreater(len(licence), 500)
                self.assertIn(licence.strip(), self.text, "run scripts/third-party-licenses.sh")

    def test_a_crate_that_brings_its_licence_has_it_here(self):
        # The standard text, with a blank where the authors go, is for a crate that brings none.
        for part in self.text.split("\n## "):
            if not re.search("<(copyright holders|owner)>", part):
                continue
            names = re.findall(r"^- \[(.+?)\]", part, re.MULTILINE)
            self.assertTrue(names, part[:200])
            for name in names:
                with self.subTest(crate=name):
                    brings = [path.name for path in self.crates[name].iterdir()
                              if re.match("licen[cs]e|copying|copyright", path.name, re.IGNORECASE)]
                    self.assertEqual(brings, [], "name it in about.toml, run scripts/third-party-licenses.sh")


if __name__ == "__main__":
    unittest.main()
