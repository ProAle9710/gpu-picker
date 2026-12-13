# GPU Picker

> **Sobre todo eficiente.**

Per-application GPU selection for **hybrid-graphics Linux laptops**, similar to the
"Graphics settings" page in Windows. Pick, for every app or game, one of:

- **Automatic**: whatever your desktop decides (normally the integrated GPU)
- **Power saving**: integrated GPU only, so the dedicated GPU stays asleep
- **High performance**: renders on the dedicated GPU (PRIME offload)

It also shows whether the dedicated GPU is suspended right now and which programs hold it.
The status is read from sysfs and `/proc`, so opening GPU Picker never wakes the GPU.

![GPU Picker](docs/screenshot.png)

*(Español más abajo.)*

## Efficient by design

- A single native **Rust** binary (~1 MB). It needs no Python and no runtime besides GTK 4 and libadwaita.
- The window is software-rendered and never opens a GPU device. It uses about 120 MB of RAM with 100 apps listed,
  about 40% less than the 1.x Python version.
- It doesn't run in the background. It writes your choice to disk and then does nothing else until you open it again.

## Supported hardware

| Integrated | Dedicated | How the dedicated GPU is selected |
|---|---|---|
| Intel / AMD | NVIDIA, proprietary driver | `__NV_PRIME_RENDER_OFFLOAD`, `__GLX_VENDOR_LIBRARY_NAME=nvidia`, NVIDIA EGL/Vulkan |
| Intel / AMD | NVIDIA, nouveau | `DRI_PRIME=1`, `MESA_VK_DEVICE_SELECT` |
| Intel / AMD | AMD Radeon | `DRI_PRIME=1`, `MESA_VK_DEVICE_SELECT` |

GPUs are detected from `/sys/bus/pci/devices`. The integrated GPU is the boot VGA device. Vulkan ICD
and GLVND EGL files are found in the standard XDG / `/etc` locations, not hard-coded.

```sh
gpu-picker --detect   # detected GPUs and the exact variables used for each mode
gpu-picker --list     # every app/game and its current mode
```

Machines with a single GPU get a "no hybrid graphics detected" page.

## What it changes

GPU Picker changes nothing outside your home directory and needs no root:

| Kind | Where |
|---|---|
| Native apps | a copy of the `.desktop` file in `~/.local/share/applications/` with `Exec=/usr/bin/env VARS… cmd` on every Exec line, plus `PrefersNonDefaultGPU` / `X-KDE-RunOnDiscreteGpu` |
| D-Bus activated apps (GNOME Terminal, Characters…) | also a copy of the D-Bus `.service` file in `~/.local/share/dbus-1/services/` |
| Flatpak apps | the `[Environment]` group of `~/.local/share/flatpak/overrides/<app-id>` |
| [Faugus Launcher](https://github.com/Faugus/faugus-launcher) games | `launch_arguments` in `faugus-launcher/games.json` |

Copies created by GPU Picker carry an `X-GpuPicker-Copy` marker. Choosing **Automatic** deletes
those copies. Overrides you wrote yourself are edited in place: only the GPU variables are added or removed.

### Things to know

- **Close the app completely before the change takes effect.** Browsers, terminals and D-Bus
  services often keep running in the background after you close their last window.
- A local `.desktop` copy hides the system one. If a package update changes the system `Exec` line,
  set the app back to Automatic and then choose the GPU again.
- **Flatpak + NVIDIA**: the app needs the `org.freedesktop.Platform.GL.nvidia-<driver-version>` extension
  that matches your host driver. GPU Picker warns you when it is missing.
- **Faugus Launcher**: close it before changing a game, because it may overwrite `games.json`.
- Steam games are not listed. Use Steam's launch options or `PrefersNonDefaultGPU` for those.

## Install

### Packages

Download the files from the [latest release](https://github.com/ProAle9710/gpu-picker/releases/latest)
(x86_64 and aarch64):

```sh
sudo dnf install ./gpu-picker-*.x86_64.rpm     # Fedora
sudo apt install ./gpu-picker_*_amd64.deb      # Debian 13+ / Ubuntu 24.04+
# Arch: build packaging/PKGBUILD with makepkg -si
```

Runtime requirements: GTK 4.12 or newer and libadwaita 1.4 or newer.

### From source

```sh
# Fedora:        sudo dnf install cargo gtk4-devel libadwaita-devel
# Debian/Ubuntu: sudo apt install cargo libgtk-4-dev libadwaita-1-dev
# Arch:          sudo pacman -S rust gtk4 libadwaita
git clone https://github.com/ProAle9710/gpu-picker && cd gpu-picker
./install.sh                # build + install in ~/.local
./install.sh --uninstall
```

Development: `make test`, `make lint`, `make rpm`, `make deb`.

The tests simulate Intel+NVIDIA, AMD+AMD, AMD+NVIDIA, Intel+nouveau and Intel+AMD machines with fake
sysfs trees. They also apply every mode to fake native, D-Bus, Flatpak and Faugus entries in a temporary home directory.

---

## Español

> **Sobre todo eficiente.**

**GPU Picker** (Selector de GPU) te deja elegir, app por app, si usa la GPU **integrada** (ahorro) o la
**dedicada** (alto rendimiento), como la «Configuración de gráficos» de Windows. Funciona con Intel o AMD
integrada y con NVIDIA (driver propietario o nouveau) o AMD Radeon como GPU dedicada.

- Es un binario nativo en Rust y no necesita Python. La ventana usa poca memoria y nunca despierta la GPU.
- Todos los cambios se guardan en tu carpeta personal, así que no necesita root. La interfaz sale en español si tu sistema está en español.
- Instalar: descarga el `.rpm` o el `.deb` de la [última versión](https://github.com/ProAle9710/gpu-picker/releases/latest), o compílalo con `./install.sh`.
- Los cambios se aplican la próxima vez que abras la app, después de cerrarla del todo. Con **Automático**, la app vuelve a su configuración original.
- Para ver qué detectó en tu equipo: `gpu-picker --detect`. Para ver el modo de cada app: `gpu-picker --list`.

## License

[GPL-3.0-or-later](LICENSE). You can use, study, modify and share GPU Picker freely.
If you distribute a modified version, it must stay open source under the same license.
