# Dependencias y guía de compilación por plataforma (`GitViewerRust`)

Guía para compilar, probar y empaquetar `GitViewerRust` desde el código fuente en **Windows**, **macOS (Apple Silicon / Intel)** y **Linux**.

---

## 1. Requisitos comunes (todas las plataformas)

1. **Rust toolchain actualizado**
   - `edition = "2024"` y `rfd = "0.18"` requieren **`rustc >= 1.92`** (recomendado instalar/actualizar con `rustup update stable`).
2. **Git instalado y en `PATH`**
   - La aplicación verifica `git --version` al iniciar y ejecuta `git` localmente para diffs, historial, stash, tags y gestión de ramas.
3. **Compilador de C**
   - Requerido por `rusqlite` (`features = ["bundled"]`) para compilar SQLite (`sqlite3.c`) estáticamente dentro del binario.
4. **Crates principales (`Cargo.toml`)**
   - `eframe = "0.31"` (UI en `egui` / `winit` / `glow`)
   - `rusqlite = "0.44"` (`bundled`, sin dependencias de `sqlite3` del sistema)
   - `rfd = "0.18"` (diálogos nativos de carpetas/archivos; en Linux usa `xdg-portal` + `wayland`)
   - `raw-window-handle = "0.6"` (solo en Windows, para barra de título/chrome en `theme.rs`)

> **Autenticación con remotos (opcional):** si usas acciones remotas (`Fetch --prune`, `Pull`, `Push`, gestión remota de ramas y tags), `GitViewerRust` reutiliza la autenticación que tengas configurada en `git` (por ejemplo `gh auth setup-git` con GitHub CLI, Git Credential Manager o llaves SSH). Si falla o pide entrada interactiva, la app muestra el comando listo para copiar o abrir en Terminal.

---

## 2. Windows (`x86_64-pc-windows-gnu`)

### Dependencias del sistema
1. **Rustup** con el target GNU:
   ```powershell
   rustup target add x86_64-pc-windows-gnu
   ```
2. **MinGW-W64** (`gcc` y `windres` en `PATH`):
   - `gcc` compila `sqlite3.c` (`rusqlite` `bundled`).
   - `windres` es requerido por `build.rs` para incrustar el icono (`assets/icon.ico`) y metadatos de versión en el `.exe`.
   - `.cargo/config.toml` ya configura el enlazado estático de `libgcc`, `libstdc++` y `winpthread` para que el `.exe` sea portable sin DLLs extra.

### Compilación y pruebas
```powershell
cargo test
cargo build --release
```
- **Binario generado:** `target\release\GitViewerRust.exe`
- **Base de datos SQLite:** `%APPDATA%\git_diff_ui\git_diff_ui.sqlite`

---

## 3. macOS (Apple Silicon `M1/M2/M3/M4` e Intel)

### Dependencias del sistema
1. **Xcode Command Line Tools** (provee `clang`, `sips`, `iconutil`, `codesign`, `ditto` y `git`):
   ```bash
   xcode-select --install
   ```
2. **Rustup**:
   ```bash
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```
   En un Mac con chip **M**, el target nativo por defecto es `aarch64-apple-darwin` (en Mac Intel es `x86_64-apple-darwin`).
3. **Opcional (autenticación GitHub):** si usas Homebrew + GitHub CLI:
   ```bash
   brew install gh
   gh auth login
   gh auth setup-git
   ```
   > `src/git.rs` inyecta automáticamente `/opt/homebrew/bin`, `/opt/homebrew/sbin`, `/usr/local/bin` y `~/.local/bin` en `PATH`, por lo que `git` encontrará `gh` incluso al abrir la app desde Finder/Dock.

### Compilación, pruebas y empaquetado `.app`
```bash
cargo test
bash scripts/package_macos.sh
```
- **App bundle generado:** `target/release/GitViewerRust.app` (puedes moverlo a `/Applications`).
- **Archivo comprimido para compartir:** `target/release/GitViewerRust-macos-arm64.zip` (en Intel será `GitViewerRust-macos-x86_64.zip`).
- **Base de datos SQLite:** `~/Library/Application Support/git_diff_ui/git_diff_ui.sqlite`

> **Nota sobre Gatekeeper (si compartes el `.app`/`.zip` sin firma de pago):** al abrirlo por primera vez en otro Mac, macOS puede bloquearlo por venir sin notarizar. Se autoriza en *Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente*, o ejecutando:
> ```bash
> xattr -cr /Applications/GitViewerRust.app
> ```

---

## 4. Linux (`x86_64` / `aarch64`)

### Dependencias del sistema para compilar
Además de `gcc`, `git` y `rustup`, `eframe` / `winit` y `rfd` (`wayland`) necesitan cabeceras de desarrollo de ventanas/teclado:

- **Ubuntu / Debian:**
  ```bash
  sudo apt update
  sudo apt install -y build-essential git pkg-config \
    libxkbcommon-dev libwayland-dev libxcb-shape0-dev libxcb-xfixes0-dev
  ```
- **Fedora:**
  ```bash
  sudo dnf install -y gcc git pkgconf-pkg-config \
    libxkbcommon-devel wayland-devel libxcb-devel
  ```
- **Arch Linux:**
  ```bash
  sudo pacman -S --needed base-devel git pkgconf libxkbcommon wayland libxcb
  ```

### Dependencias en tiempo de ejecución (runtime)
- Para los selectores nativos de carpetas/archivos (`rfd` con `xdg-portal`), el escritorio debe tener **`xdg-desktop-portal`** y un backend de portal (por ejemplo `xdg-desktop-portal-gtk`, `xdg-desktop-portal-gnome` o `xdg-desktop-portal-kde`). En la mayoría de distribuciones de escritorio ya viene preinstalado.
- Para el botón **Abrir carpeta**, se utiliza `xdg-open` (`xdg-utils`).

### Compilación y pruebas
```bash
cargo test
cargo build --release
```
- **Binario generado:** `target/release/GitViewerRust`
- **Base de datos SQLite:** `$XDG_CONFIG_HOME/git_diff_ui/git_diff_ui.sqlite` (o `~/.config/git_diff_ui/git_diff_ui.sqlite`)

---

## 5. Compilación sin conexión (`--offline` / `vendor`)

1. Si ya compilaste una vez con red en esa máquina, Cargo guarda los crates en `%USERPROFILE%\.cargo\registry` (Windows) o `~/.cargo/registry` (macOS/Linux) y puedes usar:
   ```bash
   cargo test --offline
   cargo build --release --offline
   ```
2. Si necesitas llevar el proyecto a una máquina **100% sin acceso a `crates.io`** y sin caché previa:
   ```bash
   cargo vendor
   ```
   y agrega en `.cargo/config.toml`:
   ```toml
   [source.crates-io]
   replace-with = "vendored-sources"

   [source.vendored-sources]
   directory = "vendor"
   ```
