"""Run with: python3 -m unittest discover -s tests -v"""
import json
import os
import subprocess
import sys
import tempfile
import textwrap
import unittest

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, ROOT)
import gpu_picker as gp  # noqa: E402

COMBOS = {
    "intel+nvidia": [("0000:00:02.0", "0x8086", "0x46a6", "1", "i915", "0x030000"),
                     ("0000:01:00.0", "0x10de", "0x25a5", "0", "nvidia", "0x030200")],
    "amd+amd": [("0000:05:00.0", "0x1002", "0x1638", "1", "amdgpu", "0x030000"),
                ("0000:03:00.0", "0x1002", "0x73df", "0", "amdgpu", "0x030000")],
    "amd+nvidia": [("0000:05:00.0", "0x1002", "0x1638", "1", "amdgpu", "0x030000"),
                   ("0000:01:00.0", "0x10de", "0x2520", "0", "nvidia", "0x030200")],
    "intel+nouveau": [("0000:00:02.0", "0x8086", "0x9a49", "1", "i915", "0x030000"),
                      ("0000:01:00.0", "0x10de", "0x1f95", "0", "nouveau", "0x030200")],
    "intel+amd": [("0000:00:02.0", "0x8086", "0x9a49", "1", "i915", "0x030000"),
                  ("0000:03:00.0", "0x1002", "0x73ff", "0", "amdgpu", "0x038000")],
    "intel-only": [("0000:00:02.0", "0x8086", "0x9a49", "1", "i915", "0x030000")],
}
ICDS = ["intel_icd.x86_64.json", "intel_hasvk_icd.x86_64.json", "radeon_icd.x86_64.json",
        "nvidia_icd.json", "nouveau_icd.x86_64.json", "lvp_icd.x86_64.json"]


def make_sysfs(root, combo):
    for addr, vendor, device, boot, driver, cls in COMBOS[combo]:
        d = os.path.join(root, "sys", addr)
        os.makedirs(os.path.join(d, "power"))
        os.makedirs(os.path.join(d, "drm", "renderD128"))
        drvdir = os.path.join(root, "drivers", driver)
        os.makedirs(drvdir, exist_ok=True)
        os.symlink(drvdir, os.path.join(d, "driver"))
        for name, val in (("vendor", vendor), ("device", device), ("class", cls),
                          ("power/runtime_status", "suspended")):
            with open(os.path.join(d, name), "w") as f:
                f.write(val + "\n")
        if cls.startswith("0x0300"):
            with open(os.path.join(d, "boot_vga"), "w") as f:
                f.write(boot + "\n")
        # a non-GPU device that must be ignored
    os.makedirs(os.path.join(root, "sys", "0000:00:1f.3"))
    with open(os.path.join(root, "sys", "0000:00:1f.3", "class"), "w") as f:
        f.write("0x040300\n")
    return os.path.join(root, "sys")


def make_share(root):
    share = os.path.join(root, "share")
    os.makedirs(os.path.join(share, "vulkan/icd.d"))
    os.makedirs(os.path.join(share, "glvnd/egl_vendor.d"))
    for n in ICDS:
        open(os.path.join(share, "vulkan/icd.d", n), "w").close()
    for n in ("10_nvidia.json", "50_mesa.json"):
        open(os.path.join(share, "glvnd/egl_vendor.d", n), "w").close()
    return share


class Env(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.share = make_share(self.tmp.name)
        self._old = {k: os.environ.get(k) for k in ("XDG_DATA_DIRS", "XDG_DATA_HOME", "XDG_CONFIG_DIRS")}
        os.environ["XDG_DATA_DIRS"] = self.share
        os.environ["XDG_DATA_HOME"] = os.path.join(self.tmp.name, "home")
        os.environ["XDG_CONFIG_DIRS"] = os.path.join(self.tmp.name, "nonexistent")

    def tearDown(self):
        for k, v in self._old.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v
        self.tmp.cleanup()

    def recipes(self, combo):
        root = os.path.join(self.tmp.name, combo)
        igpu, dgpu, gpus = gp.detect_gpus(make_sysfs(root, combo))
        return igpu, dgpu, gpus, (gp.EnvRecipes(igpu, dgpu) if dgpu else None)


class TestDetection(Env):
    def test_combos(self):
        expect = {"intel+nvidia": ("0x8086", "0x10de"), "amd+amd": ("0x1002", "0x1002"),
                  "amd+nvidia": ("0x1002", "0x10de"), "intel+nouveau": ("0x8086", "0x10de"),
                  "intel+amd": ("0x8086", "0x1002")}
        for combo, (iv, dv) in expect.items():
            with self.subTest(combo):
                igpu, dgpu, gpus, _r = self.recipes(combo)
                self.assertEqual(len(gpus), 2)
                self.assertEqual((igpu.vendor, dgpu.vendor), (iv, dv))
                self.assertTrue(igpu.boot_vga)

    def test_single_gpu(self):
        igpu, dgpu, gpus, r = self.recipes("intel-only")
        self.assertIsNone(dgpu)
        self.assertEqual(len(gpus), 1)

    def test_envs_roundtrip(self):
        for combo in ("intel+nvidia", "amd+amd", "amd+nvidia", "intel+nouveau", "intel+amd"):
            igpu, dgpu, _g, r = self.recipes(combo)
            for mode in (gp.IGPU, gp.DGPU):
                with self.subTest(combo=combo, mode=mode):
                    env = dict(r.native(mode))
                    self.assertEqual(gp.mode_from_env(env), mode)
                    self.assertEqual(gp.mode_from_env(dict(r.flatpak(mode))), mode)
                    self.assertTrue(set(env) <= gp.GPU_VARS, set(env) - gp.GPU_VARS)
                    vk = env.get("VK_DRIVER_FILES", "")
                    if mode == gp.IGPU:
                        self.assertNotIn("nvidia", vk)
                        self.assertNotIn("nvidia", env.get("__EGL_VENDOR_LIBRARY_FILENAMES", ""))
                        self.assertEqual(env["MESA_VK_DEVICE_SELECT"], igpu.pci_id)
                    if mode == gp.DGPU and dgpu.nvidia_proprietary:
                        self.assertEqual(env["__NV_PRIME_RENDER_OFFLOAD"], "1")
                        self.assertIn("nvidia_icd", vk)
                        self.assertNotIn("nouveau", vk)
                    if mode == gp.DGPU and not dgpu.nvidia_proprietary:
                        self.assertEqual(env["DRI_PRIME"], "1")
                        self.assertNotIn("__NV_PRIME_RENDER_OFFLOAD", env)
                        self.assertEqual(env["MESA_VK_DEVICE_SELECT"], dgpu.pci_id + "!")
            self.assertEqual(r.native(gp.AUTO), [])

    def test_nouveau_uses_nouveau_icd(self):
        _i, _d, _g, r = self.recipes("intel+nouveau")
        vk = dict(r.native(gp.DGPU))["VK_DRIVER_FILES"]
        self.assertIn("nouveau_icd", vk)
        self.assertNotIn("nvidia_icd", vk)


class TestExec(unittest.TestCase):
    def test_split(self):
        self.assertEqual(gp.split_exec("/usr/bin/env A=1 B=x/y foo --bar %U"),
                         ({"A": "1", "B": "x/y"}, ["A", "B"], "foo --bar %U"))
        self.assertEqual(gp.split_exec("foo %U"), ({}, [], "foo %U"))
        self.assertEqual(gp.split_exec("env -u X foo"), ({}, [], "env -u X foo"))

    def test_build_keeps_foreign_vars(self):
        out = gp.build_exec("env BAMF_DESKTOP_FILE_HINT=/x.desktop DRI_PRIME=1 /snap/bin/app %U",
                            [("DRI_PRIME", "0")])
        self.assertEqual(out, "/usr/bin/env BAMF_DESKTOP_FILE_HINT=/x.desktop DRI_PRIME=0 /snap/bin/app %U")

    def test_build_auto_strips(self):
        self.assertEqual(gp.build_exec("/usr/bin/env __GLX_VENDOR_LIBRARY_NAME=mesa foo %F", []), "foo %F")

    def test_build_idempotent(self):
        env = [("__NV_PRIME_RENDER_OFFLOAD", "1"), ("__GLX_VENDOR_LIBRARY_NAME", "nvidia")]
        once = gp.build_exec("foo", env)
        self.assertEqual(gp.build_exec(once, env), once)

    def test_env_with_options_is_chained(self):
        out = gp.build_exec("env -u X foo", [("DRI_PRIME", "1")])
        self.assertEqual(out, "/usr/bin/env DRI_PRIME=1 env -u X foo")

    def test_legacy_overrides_detected(self):
        # overrides written by hand before this tool existed
        intel = ("/usr/bin/env __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json "
                 "VK_DRIVER_FILES=/usr/share/vulkan/icd.d/intel_icd.x86_64.json /usr/bin/x")
        self.assertEqual(gp.mode_from_env(gp.split_exec(intel)[0]), gp.IGPU)
        self.assertEqual(gp.mode_from_env({}), gp.AUTO)


BACKEND_SCRIPT = textwrap.dedent("""
    import json, os, sys
    sys.path.insert(0, sys.argv[1])
    import gpu_picker as gp
    b = gp.backend()
    games, apps = b.collect()
    by = {a.id: a for a in apps}
    out = {"apps": sorted(by), "games": [g.gameid for g in games], "steps": []}
    for aid in ("org.example.Plain.desktop", "org.example.Dbus.desktop", "org.example.Flat.desktop"):
        a = by[aid]
        for m in (gp.IGPU, gp.DGPU, gp.AUTO):
            a.apply(m)
            out["steps"].append([aid, m, a.current()])
            if aid == "org.example.Dbus.desktop" and m == gp.DGPU:
                svc = os.path.join(os.environ["XDG_DATA_HOME"], "dbus-1/services/org.example.Dbus.service")
                out["dbus_dgpu"] = open(svc).read()
    g = games[0]
    for m in (gp.DGPU, gp.IGPU, gp.AUTO):
        g.apply(m)
        out["steps"].append([g.id, m, g.current()])
    print(json.dumps(out))
""")


class TestBackend(Env):
    """Applies every mode to fake apps in a throwaway XDG tree (needs PyGObject)."""

    def test_apply_cycle(self):
        try:
            import gi  # noqa: F401
        except ImportError:
            self.skipTest("PyGObject not installed")
        t = self.tmp.name
        sysfs = make_sysfs(os.path.join(t, "hw"), "intel+nvidia")
        apps = os.path.join(self.share, "applications")
        os.makedirs(apps)
        os.makedirs(os.path.join(self.share, "dbus-1/services"))
        entries = {
            "org.example.Plain.desktop": "Exec=true plain %U\n[Desktop Action new]\nName=New\nExec=true plain --new\n",
            "org.example.Dbus.desktop": "Exec=true dbusapp\nDBusActivatable=true\n",
            "org.example.Flat.desktop": "Exec=true run org.example.Flat\nX-Flatpak=org.example.Flat\n",
            "faugus-g.desktop": "Exec=true faugus-launcher --game mygame\n",
        }
        for name, body in entries.items():
            head = f"[Desktop Entry]\nType=Application\nName={name}\n"
            if "Desktop Action" in body:
                head = head.replace("Type=Application", "Type=Application\nActions=new;")
            with open(os.path.join(apps, name), "w") as f:
                f.write(head + body)
        with open(os.path.join(self.share, "dbus-1/services/org.example.Dbus.service"), "w") as f:
            f.write("[D-BUS Service]\nName=org.example.Dbus\nExec=/usr/bin/dbusapp --gapplication-service\n")
        home = os.environ["XDG_DATA_HOME"]
        os.makedirs(os.path.join(home, "faugus-launcher"))
        with open(os.path.join(home, "faugus-launcher/games.json"), "w") as f:
            json.dump([{"gameid": "mygame", "title": "My Game", "launch_arguments": "PROTON_LOG=1"}], f)
        env = dict(os.environ, GPU_PICKER_SYSFS=sysfs, HOME=t,
                   DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent")
        res = subprocess.run([sys.executable, "-c", BACKEND_SCRIPT, ROOT], env=env,
                             capture_output=True, text=True, timeout=60)
        self.assertEqual(res.returncode, 0, res.stderr)
        out = json.loads(res.stdout.strip().splitlines()[-1])
        self.assertEqual(out["games"], ["mygame"])
        self.assertNotIn("faugus-g.desktop", out["apps"])
        for aid, wanted, got in out["steps"]:
            self.assertEqual(wanted, got, aid)
        self.assertIn("Exec=/usr/bin/env ", out["dbus_dgpu"])
        self.assertIn("__NV_PRIME_RENDER_OFFLOAD=1", out["dbus_dgpu"])
        self.assertIn("--gapplication-service", out["dbus_dgpu"])
        self.assertNotIn("X-GpuPicker-Copy=", out["dbus_dgpu"])  # marker is a comment there
        # Automatic must leave no copies behind
        self.assertFalse(os.path.exists(os.path.join(home, "applications/org.example.Plain.desktop")))
        self.assertFalse(os.path.exists(os.path.join(home, "dbus-1/services/org.example.Dbus.service")))
        self.assertFalse(os.path.exists(os.path.join(home, "flatpak/overrides/org.example.Flat")))
        with open(os.path.join(home, "faugus-launcher/games.json")) as f:
            self.assertEqual(json.load(f)[0]["launch_arguments"], "PROTON_LOG=1")


if __name__ == "__main__":
    unittest.main()
