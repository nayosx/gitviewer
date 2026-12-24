<div align="center">
  <img src="assets/icon.png" alt="GitViewerRust icon" width="96" height="96" />
  <h1>GitViewerRust</h1>
  <p>
    <strong>Cross-platform Git repository viewer and manager written in Rust (<code>eframe</code> / <code>egui</code>)</strong><br />
    <em>Visor y gestor de repositorios Git multiplataforma en Rust (<code>eframe</code> / <code>egui</code>)</em>
  </p>
  <p>
    <a href="#english">🇺🇸 English</a> · <a href="#español">🇪🇸 Español</a>
  </p>
</div>

---

<a id="english"></a>

## 🇺🇸 English

**GitViewerRust** (`git_diff_ui`) is a fast, lightweight cross-platform desktop Git client built in Rust (`eframe` / `egui`) for inspecting diffs, resolving merge conflicts, browsing the commit graph, and managing branches, tags, remotes, and commits on **Windows**, **macOS (Apple Silicon / Intel)**, and **Linux**.

> **Built by a dev, for devs — because RAM is precious:** in times when memory is scarce and Electron/browser-based Git clients easily eat up gigabytes, **GitViewerRust** runs 100% natively in Rust (`eframe` / `egui`). **Zero telemetry, zero background bloat, zero nonsense** — just a fast, lean tool that keeps your RAM available for your actual work.

### Screenshots

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/main_gitviewer.png" alt="Main side-by-side diff view" /><br />
      <sub><strong>Light — Local changes &amp; Side-by-Side diff</strong> with syntax highlighting</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/main_dark_gitviewer.png" alt="Main side-by-side diff view in Dark mode" /><br />
      <sub><strong>Dark — Local changes &amp; Side-by-Side diff</strong></sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/graph_light_gitviewer.png" alt="Git graph in Light mode showing the Linux kernel history" /><br />
      <sub><strong>Light — Vector Git Graph</strong> with Linux kernel branches, DAG lanes, refs, and commit inspector</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/graph_dark_gitviewer.png" alt="Git graph in Dark mode showing the Linux kernel history" /><br />
      <sub><strong>Dark — Vector Git Graph</strong> with Linux kernel branches, DAG lanes, refs, and commit inspector</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/stage_selection_light.png" alt="Selecting multiple changed files to stage" /><br />
      <sub><strong>Bulk staging</strong> — select several changed files and stage them in one operation</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/settings_dark_gitviewer.png" alt="Settings in Dark mode" /><br />
      <sub><strong>Dark — Settings</strong> with theme preview, scale, language, diff, and toolbar options</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/tag_gitviewer.png" alt="Branch and Tag manager" /><br />
      <sub><strong>Branch &amp; Tag Manager</strong> (SemVer validation &amp; tag push)</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/search_gitviewer.png" alt="Split hybrid search" /><br />
      <sub><strong>Split Hybrid Search</strong> across the whole repository with code preview</sub>
    </td>
  </tr>
</table>

### Key Features

- **SQLite Project Manager**: add repositories one by one with custom aliases, tags, colors, and favorites; persists last opened session and window size.
- **Virtualized Diff Viewer**: Side-by-Side and Unified modes with built-in multi-language syntax highlighting (zero external parser crates).
- **Daily Git Workflow**: per-file and bulk `Stage` / `Unstage`, `Commit`, `Amend`, safe discard with optional `Stash` backup, and paginated `Git Log` with commit details, `Revert`, `Cherry-pick`, and `Rollback`.
- **Vector Git Graph**: interactive DAG visualization with lane allocation, Bézier curves, scope filtering (`All`, `Local only`, `Current branch`), and direct commit actions.
- **Branches, Tags, Origins & Hybrid Remote Sync**:
  - Local and remote branch management (create, switch, merge, rename, delete).
  - **Tags** tab with Git ref validation and **SemVer** validation (`vMAJOR.MINOR.PATCH`, e.g. `v1.16.13` or `v1.16.13-release`), next-version suggestions (*Patch / Minor / Major*), lightweight or annotated tags, and single-tag, `--tags`, or `--follow-tags` pushes.
  - **Origins** tab (`git remote`) to inspect where `origin` and other remotes point, add/edit/rename/remove remotes, configure a separate `--push` URL, view `HTTPS`/`SSH` protocol badges, and preview the target URL before confirming `Pull`, `Push`, or tag pushes.
  - Optional network mode (`enable_remote_branch_actions`): runs `Fetch (--prune)`, `Pull` (merge or `--rebase`), and `Push` using your system credentials, or generates ready-to-run Terminal fallback commands.
- **Interactive Conflict Resolver**: supports 2-way and `diff3` conflict markers preserving `CRLF`/`LF`, hover preview, manual editing, and delete/modify or binary conflicts.
- **Hybrid Split Search**: search across loaded diffs or the entire repository (`git grep`) with exclude patterns and a syntax-highlighted file preview (up to 2 MB).
- **Global Shortcuts, Editor & Terminal**: customizable global Git shortcuts (JSON export/import) with confirmation scripts in your terminal, plus external editor launching.
- **Themes, Localization & UI Density**:
  - Built-in **Dark**, **Light**, and 6 *Creator Themes* (`Tokyo Night`, `Dracula`, `Nord`, `Catppuccin Mocha`, `Gruvbox Dark`, `Catppuccin Latte`), plus custom `.json` theme import/export ([theme guide](themes/README.md)).
  - Automatic OS locale detection (`es` / `en`) or manual override.
  - Adaptive toolbar density: `Automatic`, `Full` (icons + text), or `Compact` (icons only).

### Merge preview and local deployment

Choose **Merge** on a graph branch, drag a branch label or bookmark onto a local branch label or bookmark, or use Quick Merge to search local and remote refs. The destination must be the active branch; switching branches is always explicit. All three entry points open the same inspector beside the graph, or an expandable section on narrow windows. The preview analyzes refs in the background and offers automatic, fast-forward only, merge commit and squash strategies. Local changes and active Git operations block execution. Source and destination IDs are checked again immediately before merging.

The graph highlights the source and target and shows temporary projected markers and dashed connections. It does not add commits to the history. Connections are drawn when their endpoint rows are visible; filtering, pagination and scrolling can hide endpoints. Squash has no projected ancestry link to the source and requires a separate commit. Git's `merge-tree --write-tree` may create unreachable objects; it does not update the worktree, index or refs. On unsupported Git versions the conflict result is unknown, not clean.

During a drag, a floating label follows the pointer and the target shows its current status. Hover analysis runs after 350 ms only for the hovered destination, is cancelled when the target changes, and caches the latest result for up to three seconds while the graph generation is unchanged. A destination that is not checked out still requires an explicit branch switch. Dropping never executes a merge. The inspector reports incoming commits and file/line counts for the comparison from the merge base to the source; these are comparison statistics, not a guarantee of the final merge result. **Compare changes** preserves the preview and provides a filterable file list alongside the existing read-only diff viewer. File metadata loads once; individual diffs load on demand, with an 8 MiB output limit per Git request and a 32 MiB diff cache. Split and inline layouts are available. Oversized or failed requests are reported explicitly.

On macOS, `scripts/deploy-local.sh --dry-run --install /path/to/GitViewerRust.app` checks the installation without replacing it. `--safe` builds offline, verifies and backs up the bundle, stages and replaces it, then runs a bounded startup and SQLite check; `--build-only`, `--status` and `--rollback` are also available. The script refuses to stop running GitViewerRust or Git processes. If a transaction was interrupted, close the application safely and use `--rollback`; an active process is never forcibly terminated. Backups are private and `--keep` defaults to three. Startup checks do not verify the complete GUI: inspect the window, projects and themes manually. This deployment helper currently supports macOS only. No incompatible SQLite schema migration is introduced by the shortcut setting.

### Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl/Cmd + F` | Filter local changed files |
| `Ctrl/Cmd + Shift + F` | Open global diff & repository search |
| `Ctrl/Cmd + Shift + M` | Quick Merge (configurable under General settings) |
| `Ctrl/Cmd + B` | Toggle project sidebar |
| `Ctrl/Cmd + R` / `F5` | Reload current project |
| `Ctrl/Cmd + +` / `-` / `0` | Zoom UI in, out, or reset scale |
| `Ctrl/Cmd + Enter` | Commit staged changes (while editing commit message) |
| `Esc` | Close active modal or overlay |

### Remotes & Authentication (GitHub CLI, GitLab, SSH & More)

**GitViewerRust** is a host-agnostic Git client (not tied to GitHub or any single platform): it works seamlessly with **GitHub, GitLab, Gitea, Forgejo, Bitbucket**, or self-hosted servers, and **never stores passwords or tokens** in its local database. Instead, it reuses whatever standard authentication your system `git` already uses:

- **GitHub CLI (`gh`) — recommended for GitHub users:** skip manual tokens and interactive password prompts:
  ```bash
  gh auth login
  gh auth setup-git
  ```
- **GitLab (`glab`), Bitbucket, Gitea, or self-hosted remotes:** works out of the box with GitLab CLI (`glab auth login`), **Git Credential Manager**, or your **SSH keys** (`ssh-add`).
- **Pairs well with Git Shortcuts:** you can save `gh` or `glab` commands (such as `gh pr create` or `glab mr create`) in **Git Shortcuts** and launch them straight into your favorite terminal ready to confirm.
- **100% offline / manual mode:** if you disable remote network actions in **Settings**, the app stays strictly local and gives you the exact command ready to copy or open in Terminal.

### Downloads / Releases

Every `v*` tag pushed to GitHub (validated against SemVer by the `validate-tag` job) triggers `.github/workflows/release.yml` and publishes native artifacts under [**Releases**](https://github.com/nayosx/gitviewer/releases):

| Platform | Architecture | Artifact |
|---|---|---|
| **Windows** | `x86_64` (`gnu`) | `GitViewerRust.exe` |
| **macOS** | Apple Silicon (`arm64` / M1–M4) | `GitViewerRust-macos-arm64.zip` (`GitViewerRust.app`) |
| **Linux** | `x86_64` | `GitViewerRust-linux-x86_64.tar.gz` |

> **macOS Gatekeeper note:** the `.app` bundle uses ad-hoc signing; on first launch, allow it via *System Settings → Privacy & Security → Open Anyway* or run `xattr -cr /Applications/GitViewerRust.app`.

### Building from Source

Prerequisites: **Rust (`rustc >= 1.92`, edition `2024`)**, **`git`** in `PATH`, and a **C compiler** (for `rusqlite` `bundled`). See [DEPENDENCIAS.md](DEPENDENCIAS.md) for OS-specific system packages.

```bash
# Clone and run tests
git clone https://github.com/nayosx/gitviewer.git
cd gitviewer
cargo test

# Build release binary (Linux / Windows)
cargo build --release

# Package .app and .zip on macOS (Apple Silicon / Intel)
bash scripts/package_macos.sh
```

### Further Documentation

- [DEPENDENCIAS.md](DEPENDENCIAS.md) — Platform dependencies and build guide (Windows, macOS, Linux).
- [GITHUB_ACTIONS.md](GITHUB_ACTIONS.md) — Multi-platform CI/CD release pipeline details.
- [themes/README.md](themes/README.md) — Custom JSON theme format and partial inheritance.

---

<a id="español"></a>

## 🇪🇸 Español

**GitViewerRust** (`git_diff_ui`) es una aplicación de escritorio rápida, ligera y sin dependencias pesadas en tiempo de ejecución para inspeccionar cambios, revisar diffs, resolver conflictos, visualizar el grafo de commits y gestionar ramas, tags, remotos y commits en **Windows**, **macOS (Apple Silicon / Intel)** y **Linux**.

> **De un dev para devs — pensado para cuidar tu memoria RAM:** en tiempos donde la RAM es escasa y cualquier cliente moderno basado en Electron o Chromium devora gigas por abrir un repositorio, **GitViewerRust** corre 100% nativo en Rust (`eframe` / `egui`). **Sin telemetría, sin procesos ocultos ni porquerías extras**: solo una herramienta directa y liviana para trabajar cómodo sin sacrificar tus recursos.

### Capturas de pantalla

<table>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/main_gitviewer.png" alt="Vista principal de diffs side-by-side" /><br />
      <sub><strong>Light — Cambios locales y diff Side-by-Side</strong> con sintaxis a color</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/main_dark_gitviewer.png" alt="Vista principal de diffs side-by-side en modo Dark" /><br />
      <sub><strong>Dark — Cambios locales y diff Side-by-Side</strong></sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/graph_light_gitviewer.png" alt="Grafo Git en modo Light con el historial del kernel Linux" /><br />
      <sub><strong>Light — Grafo Git vectorial</strong> con ramas del kernel Linux, carriles DAG, referencias e inspector de commits</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/graph_dark_gitviewer.png" alt="Grafo Git en modo Dark con el historial del kernel Linux" /><br />
      <sub><strong>Dark — Grafo Git vectorial</strong> con ramas del kernel Linux, carriles DAG, referencias e inspector de commits</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/stage_selection_light.png" alt="Selección de varios archivos modificados para stage" /><br />
      <sub><strong>Stage de varios archivos</strong> — selecciona varios cambios y agrégalos en una sola operación</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/settings_dark_gitviewer.png" alt="Configuración en modo Dark" /><br />
      <sub><strong>Dark — Configuración</strong> con vista previa de tema, escala, idioma, diff y opciones de toolbar</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="assets/screenshots/tag_gitviewer.png" alt="Gestión de Ramas y Tags" /><br />
      <sub><strong>Gestión de Ramas y Tags</strong> (validación SemVer y Push de tags)</sub>
    </td>
    <td align="center" width="50%">
      <img src="assets/screenshots/search_gitviewer.png" alt="Búsqueda híbrida dividida" /><br />
      <sub><strong>Búsqueda híbrida dividida</strong> en proyecto completo con vista previa</sub>
    </td>
  </tr>
</table>

### Características principales

- **Gestión de proyectos en SQLite**: registra repositorios uno a uno con alias, etiqueta, color y favoritos; recuerda tu último proyecto abierto y geometría de ventana.
- **Visor de diffs virtualizado**: vista *Side-by-Side* o unificada con resaltado de sintaxis multilenguaje integrado (sin crates externos de parsing).
- **Flujo de trabajo diario**: `Stage` / `Unstage` por archivo o global, `Commit`, `Amend`, descarte seguro con respaldo opcional en `Stash`, e historial paginado (`Git Log`) con detalle de commit, `Revert`, `Cherry-pick` y `Rollback`.
- **Grafo Git vectorial**: diagrama DAG interactivo con carriles, curvas Bézier, filtros de alcance (`Todas`, `Solo locales`, `Rama actual`) y acciones directas sobre cada commit.
- **Ramas, Tags, Origins y sincronización híbrida**:
  - Gestión de ramas locales y remotas (crear, cambiar, fusionar, renombrar, eliminar).
  - Pestaña **Tags** con validación de referencias Git y formato **SemVer** (`vMAJOR.MINOR.PATCH`, p. ej. `v1.16.13` o `v1.16.13-release`), sugerencias automáticas (*Patch / Minor / Major*), tags ligeros o anotados, y **Push** individual, `--tags` o `--follow-tags`.
  - Pestaña **Origins** (`git remote`) para ver a dónde apunta `origin` y cualquier otro remoto, agregar/editar/renombrar/eliminar remotos, configurar URL separada para `--push`, ver protocolo (`HTTPS`/`SSH`) y previsualizar la URL destino antes de confirmar `Pull`, `Push` o push de tags.
  - Modo de red opcional (`enable_remote_branch_actions`): ejecuta `Fetch (--prune)`, `Pull` (merge o `--rebase`) y `Push` con las credenciales de tu sistema o genera el comando listo para copiar/abrir en Terminal.
- **Resolvedor interactivo de conflictos**: soporta marcadores 2-way y `diff3` preservando `CRLF`/`LF`, previsualización al pasar el cursor, edición manual y conflictos *delete/modify* o binarios.
- **Búsqueda híbrida dividida**: busca en diffs cargados o en todo el repositorio (`git grep`) con exclusiones configurables y visor de archivos con sintaxis a color (hasta 2 MB).
- **Atajos, editor y terminal**: atajos globales personalizables (exportables/importables en JSON) listos para confirmar en terminal, además de apertura directa en tu editor externo.
- **Temas, idioma y densidad de UI**:
  - Temas integrados **Dark**, **Light** y 6 *Creator Themes* (`Tokyo Night`, `Dracula`, `Nord`, `Catppuccin Mocha`, `Gruvbox Dark`, `Catppuccin Latte`), más carga/exportación de temas `.json` ([ver guía](themes/README.md)).
  - Localización automática o manual (`es` / `en`).
  - Densidad de barra adaptable: `Automático`, `Completo` (iconos y texto) o `Compacto` (solo iconos).

### Vista previa de merge y despliegue local

Elige **Merge** en una rama del grafo, arrastra una etiqueta o marcador de rama sobre otra rama local, o usa Merge rápido para buscar referencias locales y remotas. La rama destino debe estar activa; el cambio de rama siempre es explícito. Los tres accesos abren el mismo inspector junto al grafo o, en ventanas estrechas, una sección expandible. El análisis se ejecuta en segundo plano y permite elegir estrategia automática, fast-forward only, commit de merge o squash. Los cambios locales y otras operaciones Git bloquean la ejecución. Antes de fusionar se comprueban de nuevo las referencias analizadas.

El grafo resalta origen y destino y dibuja marcadores y conexiones discontinuas temporales, sin añadir commits al historial. Las conexiones aparecen cuando sus extremos están visibles; el filtro, la paginación o el desplazamiento pueden ocultarlos. Squash no dibuja ascendencia hacia el origen y requiere un commit posterior. `merge-tree --write-tree` puede crear objetos inalcanzables, pero no actualiza el árbol de trabajo, el índice ni las referencias. Si la versión de Git no admite el análisis, el resultado de conflictos se muestra como desconocido.

Durante el arrastre, una etiqueta flotante sigue al cursor y el destino muestra su estado. El análisis al mantener el cursor se inicia después de 350 ms únicamente para el destino señalado, se cancela al cambiar de destino y reutiliza el último resultado hasta tres segundos mientras no cambie la generación del grafo. Un destino que no está activo requiere un cambio de rama explícito. Soltar nunca ejecuta un merge. El inspector muestra commits entrantes y cantidades de archivos y líneas de la comparación entre la base común y el origen; estas cifras no garantizan el resultado final. **Comparar cambios** reutiliza las tarjetas de diff y conserva la vista previa. La comparación se carga bajo demanda, limita la salida Git a 8 MiB y muestra inicialmente 50 archivos; un exceso de tamaño o un error se informan explícitamente.

En macOS, `scripts/deploy-local.sh --dry-run --install /ruta/GitViewerRust.app` comprueba la instalación sin sustituirla. `--safe` compila offline, verifica y respalda el bundle, prepara el reemplazo y comprueba el arranque y SQLite; también existen `--build-only`, `--status` y `--rollback`. El script no fuerza el cierre de procesos GitViewerRust ni Git. Si se interrumpe una transacción, cierra la aplicación de forma segura y usa `--rollback`. Los respaldos son privados y `--keep` conserva tres por defecto. La comprobación de arranque no valida toda la interfaz: revisa manualmente la ventana, los proyectos y los temas. La herramienta de despliegue solo admite macOS por ahora. La preferencia del atajo no introduce una migración incompatible del esquema SQLite.

### Atajos de teclado

| Atajo | Acción |
|---|---|
| `Ctrl/Cmd + F` | Filtrar archivos en cambios locales |
| `Ctrl/Cmd + Shift + F` | Abrir búsqueda global en diffs y repositorio |
| `Ctrl/Cmd + Shift + M` | Merge rápido (configurable en Configuración general) |
| `Ctrl/Cmd + B` | Mostrar u ocultar la barra lateral de proyectos |
| `Ctrl/Cmd + R` / `F5` | Recargar proyecto actual |
| `Ctrl/Cmd + +` / `-` / `0` | Aumentar, reducir o restablecer escala de interfaz |
| `Ctrl/Cmd + Enter` | Confirmar commit (cuando el foco está en el mensaje) |
| `Esc` | Cerrar el modal o panel superior activo |

### Remotos y autenticación (GitHub CLI, GitLab, SSH y más)

**GitViewerRust** es un cliente Git agnóstico (no está atado a GitHub ni a ningún proveedor específico): funciona con **GitHub, GitLab, Gitea, Forgejo, Bitbucket** o cualquier servidor propio, y **nunca almacena contraseñas ni tokens** en su base de datos. En su lugar, delega la autenticación a las herramientas estándar que ya tengas configuradas en `git`:

- **GitHub CLI (`gh`) — recomendado si usas GitHub:** evita contraseñas o tokens manuales en cada push:
  ```bash
  gh auth login
  gh auth setup-git
  ```
- **GitLab (`glab`), Bitbucket, Gitea o servidores propios:** usa GitLab CLI (`glab auth login`), **Git Credential Manager** o tus **llaves SSH** (`ssh-add`) ya registradas en tu sistema.
- **Integración con Atajos de Git:** también puedes guardar comandos propios de `gh` o `glab` (por ejemplo `gh pr create` o `glab mr create`) dentro de **Atajos de Git** para lanzarlos directo en tu terminal favorita listos para confirmar.
- **Modo 100% offline / manual:** si desactivas las acciones de red en **Configuración**, la app nunca toca la red y te genera el comando exacto listo para copiar o ejecutar en Terminal.

### Descarga / Releases

Cada tag de versión `v*` (validado en CI con SemVer por el job `validate-tag`) compila y publica automáticamente los binarios nativos en [**Releases**](https://github.com/nayosx/gitviewer/releases):

| Plataforma | Arquitectura | Archivo |
|---|---|---|
| **Windows** | `x86_64` (`gnu`) | `GitViewerRust.exe` |
| **macOS** | Apple Silicon (`arm64` / M1–M4) | `GitViewerRust-macos-arm64.zip` (`GitViewerRust.app`) |
| **Linux** | `x86_64` | `GitViewerRust-linux-x86_64.tar.gz` |

> **Nota en macOS (firma *ad-hoc*):** al abrir `GitViewerRust.app` por primera vez, si Gatekeeper muestra aviso, autorízalo desde *Ajustes del Sistema → Privacidad y seguridad → Abrir igualmente* o ejecuta `xattr -cr /Applications/GitViewerRust.app`.

### Compilación desde código fuente

Requisitos base: **Rust (`rustc >= 1.92`, edition `2024`)**, **`git`** en `PATH` y compilador **C** (para `rusqlite` `bundled`). Consulta las dependencias exactas por sistema en [DEPENDENCIAS.md](DEPENDENCIAS.md).

```bash
# Clonar y ejecutar pruebas
git clone https://github.com/nayosx/gitviewer.git
cd gitviewer
cargo test

# Compilar binario release (Linux / Windows)
cargo build --release

# Empaquetar .app y .zip en macOS (Apple Silicon / Intel)
bash scripts/package_macos.sh
```

### Documentación adicional

- [DEPENDENCIAS.md](DEPENDENCIAS.md) — Requisitos y compilación detallada para Windows, macOS y Linux.
- [GITHUB_ACTIONS.md](GITHUB_ACTIONS.md) — Flujo de releases multiplataforma en `.github/workflows/release.yml`.
- [themes/README.md](themes/README.md) — Creación, herencia parcial e importación de temas `.json`.
