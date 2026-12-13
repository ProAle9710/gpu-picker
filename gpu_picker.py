#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Alejandro Infante
"""GPU Picker — choose, per application, whether it runs on the integrated GPU
(power saving) or the dedicated GPU (high performance) on hybrid-graphics Linux
laptops. Think of it as Windows' "Graphics settings" for Linux.

Supported combos: Intel or AMD integrated + NVIDIA (proprietary or nouveau) or
AMD dedicated. Everything is written in the user's home, never in /usr:

  * Native apps: a copy of the .desktop file in $XDG_DATA_HOME/applications
    (and of the D-Bus .service file for DBusActivatable apps) whose Exec lines are
    prefixed with `/usr/bin/env VAR=...`.
  * Flatpak apps: [Environment] in $XDG_DATA_HOME/flatpak/overrides/<app-id>.
  * Faugus Launcher games: launch_arguments in faugus-launcher/games.json.

It never opens the GPU device nodes and never runs nvidia-smi: GPU state is read
from sysfs so opening the app does not wake a suspended dedicated GPU.
"""
import glob
import json
import os
import platform
import re
import sys

__version__ = "1.0.1"
APP_ID = "io.github.proale9710.GpuPicker"

AUTO, IGPU, DGPU = 0, 1, 2
VENDORS = {"0x8086": "Intel", "0x1002": "AMD", "0x10de": "NVIDIA"}
# Vulkan ICD manifest name prefixes per PCI vendor
ICD_PREFIXES = {
    "0x8086": ("intel_icd", "intel_hasvk_icd"),
    "0x1002": ("radeon_icd", "amd_icd"),
    "0x10de": ("nvidia_icd", "nouveau_icd"),
}
# Every variable this tool may set; they are removed before applying a new mode.
GPU_VARS = {
    "__EGL_VENDOR_LIBRARY_FILENAMES", "VK_DRIVER_FILES", "VK_ICD_FILENAMES",
    "__GLX_VENDOR_LIBRARY_NAME", "LIBVA_DRIVER_NAME", "__NV_PRIME_RENDER_OFFLOAD",
    "__VK_LAYER_NV_optimus", "DRI_PRIME", "MESA_VK_DEVICE_SELECT",
    "DXVK_FILTER_DEVICE_NAME", "VKD3D_FILTER_DEVICE_NAME",
}
# Compositors / display servers keep the dGPU nodes open all the time (and the GPU can still
# runtime-suspend), so listing them as "users" would only be noise.
COMPOSITORS = {"gnome-shell", "kwin_wayland", "kwin_x11", "Xorg", "Xwayland", "X", "sway", "Hyprland",
               "mutter", "weston", "labwc", "wayfire", "river", "niri", "cosmic-comp", "gamescope",
               "gdm-wayland-ses", "sddm-greeter", "nvidia-powerd", "nvidia-persiste", "switcheroo-cont"}
MARK = "X-GpuPicker-Copy"  # marks files created by us (deleted again on "Automatic")


# ---------------------------------------------------------------- i18n
def _lang():
    for var in ("LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"):
        v = os.environ.get(var)
        if v:
            return v.split(":")[0][:2].lower()
    return "en"


_ES = {
    "Automatic": "Automático",
    "Integrated · power saving": "Integrada · ahorro de energía",
    "Dedicated · high performance": "Dedicada · alto rendimiento",
    "Search apps and games…": "Buscar apps y juegos…",
    "Show only apps with a setting": "Mostrar solo las que tienen ajuste",
    "Dedicated GPU": "GPU dedicada",
    "Suspended (off)": "Suspendida (apagada)",
    "Active": "Encendida",
    "Used by: ": "La usan: ",
    "No app is using it": "Ninguna app la está usando",
    "Automatic = whatever the system decides (usually the integrated GPU). "
    "Changes apply the next time the app starts: close it completely first.":
        "Automático = lo que decida el sistema (casi siempre la integrada). "
        "Los cambios se aplican la próxima vez que abras la app: ciérrala del todo antes.",
    "Games (Faugus Launcher)": "Juegos (Faugus Launcher)",
    "Applications": "Aplicaciones",
    "Native": "Nativa",
    "Flatpak": "Flatpak",
    "Faugus game": "Juego de Faugus",
    " · requests the dedicated GPU by default": " · por defecto pide la dedicada",
    " · install {ext} to use the dedicated GPU": " · instala {ext} para usar la dedicada",
    "{name}: {mode}. Restart it to apply.": "{name}: {mode}. Reiníciala para aplicarlo.",
    "{name}: Flatpak needs {ext} to use the dedicated GPU":
        "{name}: el Flatpak necesita {ext} para usar la dedicada",
    "Could not change {name}: {err}": "No se pudo cambiar {name}: {err}",
    "Close Faugus Launcher first: it may overwrite this change.":
        "Cierra Faugus Launcher antes: puede sobrescribir este cambio.",
    "No hybrid graphics detected": "No se detectaron gráficos híbridos",
    "This tool needs two GPUs (integrated + dedicated). Found: {gpus}":
        "Esta herramienta necesita dos GPUs (integrada + dedicada). Encontradas: {gpus}",
    "none": "ninguna",
    "the change was not saved": "el cambio no se guardó",
}


def _(s):
    return _ES.get(s, s) if _lang() == "es" else s


# ---------------------------------------------------------------- hardware
class Gpu:
    def __init__(self, path):
        self.path = path
        self.addr = os.path.basename(path)
        self.vendor = _read(f"{path}/vendor")
        self.device = _read(f"{path}/device")
        self.boot_vga = _read(f"{path}/boot_vga") == "1"
        drv = os.path.realpath(f"{path}/driver") if os.path.exists(f"{path}/driver") else ""
        self.driver = os.path.basename(drv)
        try:
            self.drm = sorted(os.listdir(f"{path}/drm"))
        except OSError:
            self.drm = []

    @property
    def pci_id(self):  # "10de:25a5" as used by MESA_VK_DEVICE_SELECT
        return f"{self.vendor[2:]}:{self.device[2:]}"

    @property
    def vendor_name(self):
        return VENDORS.get(self.vendor, self.vendor)

    @property
    def nvidia_proprietary(self):
        return self.vendor == "0x10de" and self.driver == "nvidia"

    def runtime_status(self):
        return _read(f"{self.path}/power/runtime_status") or "unknown"

    def device_nodes(self):
        nodes = {f"/dev/dri/{n}" for n in self.drm if n.startswith(("card", "renderD"))}
        return nodes

    def __repr__(self):
        return f"{self.vendor_name} {self.pci_id} ({self.driver or 'no driver'})"


def _read(path):
    try:
        with open(path) as f:
            return f.read().strip()
    except OSError:
        return ""


def detect_gpus(sysfs=None):
    """-> (igpu, dgpu, all_gpus); igpu/dgpu are None when not found."""
    sysfs = sysfs or os.environ.get("GPU_PICKER_SYSFS", "/sys/bus/pci/devices")
    gpus = [Gpu(p) for p in sorted(glob.glob(f"{sysfs}/*"))
            if _read(f"{p}/class").startswith("0x03")]
    if len(gpus) < 2:
        return None, None, gpus
    # The integrated GPU is the boot VGA device; fall back to Intel, then to the first one.
    igpu = next((g for g in gpus if g.boot_vga), None) \
        or next((g for g in gpus if g.vendor == "0x8086"), None) or gpus[0]
    others = [g for g in gpus if g is not igpu]
    dgpu = next((g for g in others if g.vendor == "0x10de"), None) or others[0]
    return igpu, dgpu, gpus


# ---------------------------------------------------------------- driver files
def _data_dirs():
    dirs = [os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")]
    dirs += (os.environ.get("XDG_DATA_DIRS") or "/usr/local/share:/usr/share").split(":")
    return [d for d in dirs if d]


def _config_dirs():
    return ["/etc"] + [d for d in (os.environ.get("XDG_CONFIG_DIRS") or "/etc/xdg").split(":") if d]


def find_vk_icds(gpu):
    seen, out = set(), []
    prefixes = ICD_PREFIXES.get(gpu.vendor, ())
    if gpu.vendor == "0x10de":  # only the ICD of the driver actually bound
        prefixes = ("nvidia_icd",) if gpu.nvidia_proprietary else ("nouveau_icd",)
    for base in _config_dirs() + _data_dirs():
        for path in sorted(glob.glob(os.path.join(base, "vulkan/icd.d/*.json"))):
            name = os.path.basename(path)
            if name.startswith(prefixes) and name not in seen:
                seen.add(name)
                out.append(path)
    return out


def find_egl_vendor(name):
    for base in _config_dirs() + _data_dirs():
        p = os.path.join(base, "glvnd/egl_vendor.d", name)
        if os.path.isfile(p):
            return p
    return None


def find_va_driver(name):
    pats = [f"/usr/lib*/dri/{name}_drv_video.so", f"/usr/lib/*/dri/{name}_drv_video.so",
            f"/usr/lib*/dri-nonfree/{name}_drv_video.so"]
    return any(glob.glob(p) for p in pats)


class EnvRecipes:
    """Computes the environment variables for each mode on this machine."""

    def __init__(self, igpu, dgpu):
        self.igpu, self.dgpu = igpu, dgpu
        self.mesa_egl = find_egl_vendor("50_mesa.json")
        self.nvidia_egl = find_egl_vendor("10_nvidia.json")
        self.igpu_icds = find_vk_icds(igpu) if igpu else []
        self.dgpu_icds = find_vk_icds(dgpu) if dgpu else []
        # amd + amd: the same ICD serves both GPUs, MESA_VK_DEVICE_SELECT picks one
        if dgpu and igpu and dgpu.vendor == igpu.vendor:
            self.dgpu_icds = []

    def native(self, mode):
        if mode == IGPU:
            return self._igpu()
        if mode == DGPU:
            return self._dgpu()
        return []

    def _vk(self, files):
        if not files:
            return []
        v = ":".join(files)
        # VK_DRIVER_FILES (loader >= 1.3.207) and the older VK_ICD_FILENAMES
        return [("VK_DRIVER_FILES", v), ("VK_ICD_FILENAMES", v)]

    def _igpu(self):
        g = self.igpu
        env = []
        if self.mesa_egl:
            env.append(("__EGL_VENDOR_LIBRARY_FILENAMES", self.mesa_egl))
        env += self._vk(self.igpu_icds)
        env.append(("__GLX_VENDOR_LIBRARY_NAME", "mesa"))
        env.append(("MESA_VK_DEVICE_SELECT", g.pci_id))
        if g.vendor == "0x8086" and find_va_driver("iHD"):
            env.append(("LIBVA_DRIVER_NAME", "iHD"))
        elif g.vendor == "0x1002" and find_va_driver("radeonsi"):
            env.append(("LIBVA_DRIVER_NAME", "radeonsi"))
        return env

    def _dgpu(self):
        g = self.dgpu
        icds = self.dgpu_icds + self.igpu_icds  # undo any inherited "integrated only" list
        if g.nvidia_proprietary:
            env = []
            eg = [p for p in (self.nvidia_egl, self.mesa_egl) if p]
            if eg:
                env.append(("__EGL_VENDOR_LIBRARY_FILENAMES", ":".join(eg)))
            env += self._vk(icds)
            env += [("__NV_PRIME_RENDER_OFFLOAD", "1"), ("__GLX_VENDOR_LIBRARY_NAME", "nvidia"),
                    ("__VK_LAYER_NV_optimus", "NVIDIA_only"), ("DRI_PRIME", "1"),
                    ("MESA_VK_DEVICE_SELECT", g.pci_id),
                    ("DXVK_FILTER_DEVICE_NAME", "NVIDIA"), ("VKD3D_FILTER_DEVICE_NAME", "NVIDIA")]
            return env
        # Mesa driver on the dedicated GPU (AMD, nouveau): PRIME via DRI_PRIME
        env = []
        if self.mesa_egl:
            env.append(("__EGL_VENDOR_LIBRARY_FILENAMES", self.mesa_egl))
        env += self._vk(icds)
        env += [("__GLX_VENDOR_LIBRARY_NAME", "mesa"), ("DRI_PRIME", "1"),
                ("MESA_VK_DEVICE_SELECT", g.pci_id + "!")]
        return env

    # Flatpak: drivers live inside the GL runtime extensions, at sandbox paths.
    def flatpak(self, mode):
        triplet = f"{platform.machine()}-linux-gnu"
        gl = f"/usr/lib/{triplet}/GL"
        if mode == IGPU:
            env = [("__EGL_VENDOR_LIBRARY_FILENAMES", f"{gl}/default/share/glvnd/egl_vendor.d/50_mesa.json")]
            icds = sorted({os.path.basename(p) for p in self.igpu_icds
                           if platform.machine() in os.path.basename(p)})
            if icds:
                env.append(("VK_DRIVER_FILES", ":".join(f"{gl}/vulkan/icd.d/{n}" for n in icds)))
            env += [("__GLX_VENDOR_LIBRARY_NAME", "mesa"), ("MESA_VK_DEVICE_SELECT", self.igpu.pci_id)]
            return env
        if mode == DGPU:
            if self.dgpu.nvidia_proprietary:
                return [("__NV_PRIME_RENDER_OFFLOAD", "1"), ("__GLX_VENDOR_LIBRARY_NAME", "nvidia"),
                        ("__VK_LAYER_NV_optimus", "NVIDIA_only")]
            return [("DRI_PRIME", "1"), ("MESA_VK_DEVICE_SELECT", self.dgpu.pci_id + "!")]
        return []


def mode_from_env(env):
    """Guess the mode an environment selects."""
    if env.get("__NV_PRIME_RENDER_OFFLOAD") == "1" or env.get("__GLX_VENDOR_LIBRARY_NAME") == "nvidia":
        return DGPU
    prime = env.get("DRI_PRIME", "")
    if prime and prime != "0":
        return DGPU
    if prime == "0":
        return IGPU
    egl = env.get("__EGL_VENDOR_LIBRARY_FILENAMES", "")
    if (egl and "nvidia" not in egl) or env.get("__GLX_VENDOR_LIBRARY_NAME") == "mesa" \
            or env.get("VK_DRIVER_FILES") or env.get("VK_ICD_FILENAMES"):
        return IGPU
    return AUTO


# ---------------------------------------------------------------- Exec lines
_ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=\S*$")


def split_exec(exec_line):
    """'/usr/bin/env A=1 B=2 cmd args' -> ({A:1, B:2}, [A, B], 'cmd args')."""
    toks = exec_line.split(" ")
    env, order, i = {}, [], 0
    if toks and toks[0] in ("env", "/usr/bin/env", "/bin/env"):
        i = 1
        while i < len(toks) and _ASSIGN.match(toks[i]):
            k, v = toks[i].split("=", 1)
            env[k] = v
            order.append(k)
            i += 1
        if i == 1:  # "env" with options or nothing to strip: leave it alone
            return {}, [], exec_line
    return env, order, " ".join(toks[i:])


def build_exec(exec_line, new_env):
    env, order, cmd = split_exec(exec_line)
    pairs = [(k, env[k]) for k in order if k not in GPU_VARS] + list(new_env)
    if not pairs:
        return cmd
    return "/usr/bin/env " + " ".join(f"{k}={v}" for k, v in pairs) + " " + cmd


def env_from_args(args):
    return dict(t.split("=", 1) for t in args.split() if _ASSIGN.match(t))


def nvidia_driver_version():
    return _read("/sys/module/nvidia/version")


def flatpak_nvidia_ext():
    """Name of the GL extension matching the host NVIDIA driver, and whether it is installed."""
    ver = nvidia_driver_version()
    if not ver:
        return None, True
    ext = "org.freedesktop.Platform.GL.nvidia-" + ver.replace(".", "-")
    bases = ["/var/lib/flatpak/runtime", os.path.join(_data_dirs()[0], "flatpak/runtime")]
    return ext, any(os.path.isdir(os.path.join(b, ext)) for b in bases)


# ---------------------------------------------------------------- GTK part
def backend():
    """App/game models. Needs GLib/Gio only (no display), so it can be tested headless."""
    import types

    import gi
    from gi.repository import Gio, GLib

    # GLib >= 2.86 moved DesktopAppInfo to GioUnix (Gio's is deprecated). Older GLib (e.g. 2.80
    # on Ubuntu 24.04) also ships a GioUnix typelib, but loading it breaks the Gio methods.
    DesktopAppInfo = Gio.DesktopAppInfo
    if (GLib.MAJOR_VERSION, GLib.MINOR_VERSION) >= (2, 86):
        try:
            gi.require_version("GioUnix", "2.0")
            from gi.repository import GioUnix
            DesktopAppInfo = GioUnix.DesktopAppInfo
        except (ValueError, ImportError, AttributeError):
            pass

    user_data = GLib.get_user_data_dir()
    local_apps = os.path.join(user_data, "applications")
    local_dbus = os.path.join(user_data, "dbus-1/services")
    flatpak_ovr = os.path.join(user_data, "flatpak/overrides")

    def load_kf(path):
        kf = GLib.KeyFile()
        kf.load_from_file(path, GLib.KeyFileFlags.KEEP_COMMENTS | GLib.KeyFileFlags.KEEP_TRANSLATIONS)
        return kf

    def kf_get(kf, group, key):
        try:
            return kf.get_string(group, key)
        except GLib.Error:
            return None

    def kf_has(kf, group, key):
        try:
            return key in kf.get_keys(group)[0]
        except GLib.Error:
            return False

    def kf_remove(kf, group, key):
        try:
            kf.remove_key(group, key)
        except GLib.Error:
            pass

    def system_file(subdir, name):
        for d in GLib.get_system_data_dirs():
            p = os.path.join(d, subdir, name)
            if os.path.isfile(p):
                return p
        return None

    def run_quiet(argv_):
        try:
            Gio.Subprocess.new(argv_, Gio.SubprocessFlags.STDOUT_SILENCE | Gio.SubprocessFlags.STDERR_SILENCE)
        except GLib.Error:
            pass  # tool not installed: not critical

    igpu, dgpu, gpus = detect_gpus()
    recipes = EnvRecipes(igpu, dgpu) if dgpu else None

    class NativeApp:
        kind = "native"

        def __init__(self, info):
            self.info = info
            self.id = info.get_id()
            self.name = info.get_display_name()
            self.icon = info.get_icon()
            self.local = os.path.join(local_apps, self.id)
            self.dbus = info.get_boolean("DBusActivatable")
            self.prefers_dgpu = info.get_boolean("PrefersNonDefaultGPU")

        @property
        def bus_name(self):
            return self.id[:-len(".desktop")] if self.id.endswith(".desktop") else self.id

        def current(self):
            path = self.local if os.path.isfile(self.local) else self.info.get_filename()
            try:
                exec_line = kf_get(load_kf(path), "Desktop Entry", "Exec") or ""
            except GLib.Error:
                exec_line = ""
            mode = mode_from_env(split_exec(exec_line)[0])
            svc = os.path.join(local_dbus, self.bus_name + ".service")
            if mode == AUTO and self.dbus and os.path.isfile(svc):
                try:
                    mode = mode_from_env(split_exec(kf_get(load_kf(svc), "D-BUS Service", "Exec") or "")[0])
                except GLib.Error:
                    pass
            return mode

        def subtitle(self):
            return _("Native") + (_(" · requests the dedicated GPU by default") if self.prefers_dgpu else "")

        def apply(self, mode):
            new_env = recipes.native(mode)
            fn = self.info.get_filename() or ""
            # system copy; ids like "kde-foo.desktop" may live in applications/kde/foo.desktop
            src = system_file("applications", self.id) or \
                (fn if fn and not fn.startswith(local_apps + os.sep) else None)
            os.makedirs(local_apps, exist_ok=True)
            if os.path.isfile(self.local):
                kf = load_kf(self.local)
                ours = kf_has(kf, "Desktop Entry", MARK)
            else:
                kf = load_kf(src or self.info.get_filename())
                ours = True
            if mode == AUTO and ours and src:
                if os.path.isfile(self.local):
                    os.remove(self.local)
            else:
                for g in kf.get_groups()[0]:
                    ex = kf_get(kf, g, "Exec")
                    if ex is not None:
                        kf.set_string(g, "Exec", build_exec(ex, new_env))
                if mode == AUTO:
                    src_kf = load_kf(src) if src else None
                    for key in ("PrefersNonDefaultGPU", "X-KDE-RunOnDiscreteGpu"):
                        val = kf_get(src_kf, "Desktop Entry", key) if src_kf else None
                        if val is None:
                            kf_remove(kf, "Desktop Entry", key)
                        else:
                            kf.set_string("Desktop Entry", key, val)
                else:
                    # GNOME / KDE launch hints, kept consistent with the env
                    kf.set_boolean("Desktop Entry", "PrefersNonDefaultGPU", mode == DGPU)
                    kf.set_boolean("Desktop Entry", "X-KDE-RunOnDiscreteGpu", mode == DGPU)
                if ours:
                    kf.set_boolean("Desktop Entry", MARK, True)
                kf.save_to_file(self.local)
            if self.dbus:
                self._apply_dbus(mode, new_env)
            run_quiet(["update-desktop-database", local_apps])

        def _apply_dbus(self, mode, new_env):
            local = os.path.join(local_dbus, self.bus_name + ".service")
            src = system_file("dbus-1/services", self.bus_name + ".service")
            if os.path.isfile(local):
                kf = load_kf(local)
                try:  # a comment, not a key: dbus-daemon/dbus-broker only expect known keys
                    ours = MARK in (kf.get_comment("D-BUS Service", None) or "")
                except GLib.Error:
                    ours = False
            elif src:
                kf, ours = load_kf(src), True
            else:
                return
            if mode == AUTO and ours and src:
                if os.path.isfile(local):
                    os.remove(local)
            else:
                ex = kf_get(kf, "D-BUS Service", "Exec")
                if ex is None:
                    return
                kf.set_string("D-BUS Service", "Exec", build_exec(ex, new_env))
                if ours:
                    kf.set_comment("D-BUS Service", None, " " + MARK)
                os.makedirs(local_dbus, exist_ok=True)
                kf.save_to_file(local)
            try:
                Gio.bus_get_sync(Gio.BusType.SESSION).call_sync(
                    "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus",
                    "ReloadConfig", None, None, Gio.DBusCallFlags.NONE, 2000)
            except GLib.Error:
                pass

    class FlatpakApp:
        kind = "flatpak"

        def __init__(self, info, app_id):
            self.info = info
            self.id = info.get_id()
            self.flatpak_id = app_id
            self.name = info.get_display_name()
            self.icon = info.get_icon()
            self.path = os.path.join(flatpak_ovr, app_id)

        def _kf(self):
            kf = GLib.KeyFile()
            if os.path.isfile(self.path):
                kf.load_from_file(self.path, GLib.KeyFileFlags.KEEP_COMMENTS)
            return kf

        def current(self):
            kf = self._kf()
            env = {}
            if kf.has_group("Environment"):
                for k in kf.get_keys("Environment")[0]:
                    env[k] = kf.get_string("Environment", k)
            return mode_from_env(env)

        def subtitle(self):
            ext, ok = flatpak_nvidia_ext()
            s = _("Flatpak")
            if dgpu and dgpu.nvidia_proprietary and ext and not ok:
                s += _(" · install {ext} to use the dedicated GPU").format(ext=ext)
            return s

        def apply(self, mode):
            kf = self._kf()
            if kf.has_group("Environment"):
                for k in kf.get_keys("Environment")[0]:
                    if k in GPU_VARS:
                        kf.remove_key("Environment", k)
            for k, v in recipes.flatpak(mode):
                kf.set_string("Environment", k, v)
            if kf.has_group("Environment") and not kf.get_keys("Environment")[0]:
                kf.remove_group("Environment")
            os.makedirs(flatpak_ovr, exist_ok=True)
            if kf.get_groups()[0]:
                kf.save_to_file(self.path)
            elif os.path.isfile(self.path):
                os.remove(self.path)

    class FaugusGame:
        kind = "game"

        def __init__(self, games_file, game, icon):
            self.games_file = games_file
            self.gameid = game["gameid"]
            self.id = "faugus:" + self.gameid
            self.name = game.get("title") or self.gameid
            self.icon = icon
            self.args = game.get("launch_arguments") or ""

        def current(self):
            return mode_from_env(env_from_args(self.args))

        def subtitle(self):
            return _("Faugus game")

        def apply(self, mode):
            with open(self.games_file) as f:
                games = json.load(f)
            for g in games:
                if isinstance(g, dict) and g.get("gameid") == self.gameid:
                    rest = [t for t in (g.get("launch_arguments") or "").split()
                            if not (_ASSIGN.match(t) and t.split("=", 1)[0] in GPU_VARS)]
                    g["launch_arguments"] = " ".join([f"{k}={v}" for k, v in recipes.native(mode)] + rest)
                    self.args = g["launch_arguments"]
            tmp = self.games_file + ".tmp"
            with open(tmp, "w") as f:
                json.dump(games, f, indent=4, ensure_ascii=False)
            os.replace(tmp, self.games_file)

    def faugus_games_file():
        cands = [os.path.join(user_data, "faugus-launcher/games.json"),
                 os.path.join(GLib.get_user_config_dir(), "faugus-launcher/games.json"),
                 os.path.expanduser("~/.var/app/io.github.Faugus.faugus-launcher/data/faugus-launcher/games.json"),
                 os.path.expanduser("~/.var/app/io.github.Faugus.faugus-launcher/config/faugus-launcher/games.json")]
        return next((c for c in cands if os.path.isfile(c)), None)

    def faugus_running():
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                with open(f"/proc/{pid}/cmdline", "rb") as f:
                    cmd = f.read().split(b"\0")
            except OSError:
                continue
            if any(os.path.basename(c) in (b"faugus-launcher", b"faugus_launcher.py") for c in cmd[:2]) \
                    and b"--game" not in cmd:
                return True
        return False

    def collect():
        apps, faugus_desktop = [], {}
        for info in Gio.AppInfo.get_all():
            if not isinstance(info, DesktopAppInfo) or not info.should_show() or not info.get_id():
                continue
            if info.get_id() == APP_ID + ".desktop":
                continue
            exe = info.get_string("Exec") or ""
            m = re.search(r"faugus.*--game\s+(\S+)", exe)
            if m:
                faugus_desktop[m.group(1)] = info
                continue
            fp = info.get_string("X-Flatpak")
            apps.append(FlatpakApp(info, fp) if fp else NativeApp(info))
        games = []
        gfile = faugus_games_file()
        if gfile:
            try:
                with open(gfile) as f:
                    data = json.load(f)
            except (OSError, ValueError):
                data = []
            icons_dir = os.path.join(os.path.dirname(gfile), "icons")
            for g in data if isinstance(data, list) else []:
                if not isinstance(g, dict) or "gameid" not in g:
                    continue
                info = faugus_desktop.get(g["gameid"])
                icon = info.get_icon() if info else None
                ip = os.path.join(icons_dir, g["gameid"] + ".png")
                if icon is None and os.path.isfile(ip):
                    icon = Gio.FileIcon.new(Gio.File.new_for_path(ip))
                games.append(FaugusGame(gfile, g, icon))
        key = lambda a: a.name.casefold()  # noqa: E731
        return sorted(games, key=key), sorted(apps, key=key)

    def dgpu_users():
        nodes = dgpu.device_nodes()
        nv = dgpu.nvidia_proprietary
        users = {}
        for pid in filter(str.isdigit, os.listdir("/proc")):
            try:
                fds = os.listdir(f"/proc/{pid}/fd")
            except OSError:
                continue
            for fd in fds:
                try:
                    t = os.readlink(f"/proc/{pid}/fd/{fd}")
                except OSError:
                    continue
                # nvidiactl/nvidia-modeset are shared; only the per-GPU node counts
                if t in nodes or (nv and re.fullmatch(r"/dev/nvidia\d+", t)):
                    comm = _read(f"/proc/{pid}/comm") or pid
                    if comm not in COMPOSITORS:
                        users[comm] = users.get(comm, 0) + 1
                    break
        return users

    return types.SimpleNamespace(
        igpu=igpu, dgpu=dgpu, gpus=gpus, recipes=recipes, collect=collect, dgpu_users=dgpu_users,
        faugus_running=faugus_running, NativeApp=NativeApp, FlatpakApp=FlatpakApp, FaugusGame=FaugusGame)


def run_gui(argv):
    import gi
    gi.require_version("Gtk", "4.0")
    gi.require_version("Adw", "1")
    from gi.repository import Adw, Gio, GLib, Gtk

    b = backend()
    igpu, dgpu, gpus = b.igpu, b.dgpu, b.gpus
    collect, dgpu_users, faugus_running = b.collect, b.dgpu_users, b.faugus_running

    labels = [_("Automatic"), _("Integrated · power saving"), _("Dedicated · high performance")]

    class Window(Adw.ApplicationWindow):
        def __init__(self, app):
            super().__init__(application=app, title="GPU Picker")
            self.set_default_size(720, 820)
            self.toasts = Adw.ToastOverlay()
            tv = Adw.ToolbarView()
            header = Adw.HeaderBar()
            tv.add_top_bar(header)
            tv.set_content(self.toasts)
            self.set_content(tv)
            self.rows = []

            if not dgpu:
                gl = ", ".join(map(repr, gpus)) or _("none")
                self.toasts.set_child(Adw.StatusPage(
                    icon_name="video-display-symbolic", title=_("No hybrid graphics detected"),
                    description=_("This tool needs two GPUs (integrated + dedicated). Found: {gpus}").format(gpus=gl)))
                return

            self.search = Gtk.SearchEntry(hexpand=True)
            self.search.set_placeholder_text(_("Search apps and games…"))
            self.search.connect("search-changed", lambda *_a: self.refilter())
            header.set_title_widget(self.search)
            self.only_custom = Gtk.ToggleButton(icon_name="view-filter-symbolic",
                                                tooltip_text=_("Show only apps with a setting"))
            self.only_custom.connect("toggled", lambda *_a: self.refilter())
            header.pack_end(self.only_custom)

            page = Adw.PreferencesPage()
            grp = Adw.PreferencesGroup(title=_("Dedicated GPU"),
                                       description=f"{igpu!r}  +  {dgpu!r}")
            self.status_row = Adw.ActionRow()
            self.status_icon = Gtk.Image(pixel_size=24)
            self.status_row.add_prefix(self.status_icon)
            grp.add(self.status_row)
            page.add(grp)
            page.add(Adw.PreferencesGroup(description=_(
                "Automatic = whatever the system decides (usually the integrated GPU). "
                "Changes apply the next time the app starts: close it completely first.")))

            games, apps = collect()
            if games:
                g = Adw.PreferencesGroup(title=_("Games (Faugus Launcher)"))
                for it in games:
                    g.add(self.make_row(it))
                page.add(g)
            g = Adw.PreferencesGroup(title=_("Applications"))
            for it in apps:
                g.add(self.make_row(it))
            page.add(g)
            self.toasts.set_child(page)
            self.update_status()
            GLib.timeout_add_seconds(5, self.update_status)

        def make_row(self, item):
            row = Adw.ComboRow(title=GLib.markup_escape_text(item.name),
                               subtitle=GLib.markup_escape_text(item.subtitle()),
                               model=Gtk.StringList.new(labels))
            img = Gtk.Image(pixel_size=32)
            if item.icon:
                img.set_from_gicon(item.icon)
            else:
                img.set_from_icon_name("application-x-executable")
            row.add_prefix(img)
            row.set_selected(item.current())
            row.item, row.busy = item, False
            row.connect("notify::selected", self.on_changed)
            self.rows.append(row)
            return row

        def toast(self, msg):
            self.toasts.add_toast(Adw.Toast(title=GLib.markup_escape_text(msg), timeout=4))

        def on_changed(self, row, _pspec):
            if row.busy:
                return
            mode, item = row.get_selected(), row.item
            try:
                item.apply(mode)
                if item.current() != mode:
                    raise RuntimeError(_("the change was not saved"))
                msg = _("{name}: {mode}. Restart it to apply.").format(name=item.name, mode=labels[mode])
                if item.kind == "flatpak" and mode == DGPU and dgpu.nvidia_proprietary:
                    ext, ok = flatpak_nvidia_ext()
                    if ext and not ok:
                        msg = _("{name}: Flatpak needs {ext} to use the dedicated GPU").format(
                            name=item.name, ext=ext)
                if item.kind == "game" and faugus_running():
                    msg = _("Close Faugus Launcher first: it may overwrite this change.")
            except Exception as e:  # noqa: BLE001 - show any failure to the user
                msg = _("Could not change {name}: {err}").format(name=item.name, err=e)
                row.busy = True
                try:
                    row.set_selected(item.current())
                finally:
                    row.busy = False
            self.toast(msg)
            self.refilter()

        def refilter(self):
            q = self.search.get_text().casefold()
            only = self.only_custom.get_active()
            for r in self.rows:
                r.set_visible(q in r.item.name.casefold() and (not only or r.get_selected() != AUTO))

        def update_status(self):
            if not self.get_visible():
                return True
            st = dgpu.runtime_status()
            if st == "suspended":
                self.status_icon.set_from_icon_name("weather-clear-night-symbolic")
                self.status_row.set_title(_("Suspended (off)"))
            else:
                self.status_icon.set_from_icon_name("power-profile-performance-symbolic")
                self.status_row.set_title(_("Active") if st == "active" else st)
            users = dgpu_users()
            sub = (_("Used by: ") + ", ".join(sorted(users))) if users else _("No app is using it")
            self.status_row.set_subtitle(GLib.markup_escape_text(sub))
            return True

    class App(Adw.Application):
        def __init__(self):
            super().__init__(application_id=APP_ID, flags=Gio.ApplicationFlags.DEFAULT_FLAGS)

        def do_activate(self):
            (self.get_active_window() or Window(self)).present()

    return App().run(argv)


def keep_self_on_igpu():
    """Render this window on the integrated GPU so opening it doesn't wake the dedicated one."""
    if os.environ.get("GPU_PICKER_ANY_GPU"):
        return
    igpu, dgpu, _gpus = detect_gpus()
    if dgpu:
        for k, v in EnvRecipes(igpu, dgpu).native(IGPU):
            if k != "LIBVA_DRIVER_NAME":
                os.environ[k] = v


def main(argv=None):
    argv = sys.argv if argv is None else argv
    if "--version" in argv:
        print(__version__)
        return 0
    if "--detect" in argv:
        igpu, dgpu, gpus = detect_gpus()
        print("GPUs:", gpus)
        print("integrated:", igpu, "| dedicated:", dgpu)
        if dgpu:
            r = EnvRecipes(igpu, dgpu)
            for m, n in ((IGPU, "integrated"), (DGPU, "dedicated")):
                print(f"\n[{n}]")
                for k, v in r.native(m):
                    print(f"  {k}={v}")
        return 0
    keep_self_on_igpu()
    return run_gui(argv)


if __name__ == "__main__":
    sys.exit(main())
