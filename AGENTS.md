# AGENTS.md

Guía de contexto rápido para agentes de IA que trabajen en `git_diff_ui`.

## 1. Propósito y arquitectura

Aplicación de escritorio en **Rust** (`edition = "2024"`) que funciona como **visor y gestor de repositorios Git**:

- [src/main.rs](src/main.rs): UI principal en `eframe`/`egui` (`0.31`), estado global de la app, barra lateral de proyectos, visor de cambios locales, panel derecho de preparados/commit, banner de actividad/avisos remotos y coordinación de vistas/modales.
- [src/search_view.rs](src/search_view.rs), [src/settings_modal.rs](src/settings_modal.rs), [src/shortcuts_modal.rs](src/shortcuts_modal.rs), [src/history_modals.rs](src/history_modals.rs) y [src/branch_modals.rs](src/branch_modals.rs): submódulos de UI para búsqueda híbrida en vista dividida con visor de código, configuración (con vista previa en vivo de temas), atajos globales, historial/stash/rollback/revert/cherry-pick y gestión de ramas/tags/Origins (`git remote`)/merge/pull/push.
- [src/db.rs](src/db.rs): capa de persistencia en SQLite (`rusqlite 0.44` con `bundled`). Administra `settings` (incluyendo exclusiones de búsqueda, estado del visualizador de archivos y tema activo), `projects` y `git_shortcuts`, normalización de rutas en Windows y migración única desde el antiguo `config.txt`.
- [src/git.rs](src/git.rs): ejecución de comandos `git` locales (`status`, `diff`, `add`, `restore --staged`/`rm --cached`, `commit`, `log` paginado y multi-rama, `diff-tree`/`show`, `reset`, `revert`, `cherry-pick`, `merge`/`rebase` estado, `stash`, gestión y validación SemVer de `tag`, gestión local de `remote` `add`/`set-url`/`rename`/`remove`) y acciones de red híbridas opcionales (`fetch --prune`, `pull`, `push` con `--follow-tags`, gestión remota de ramas y tags con `GIT_TERMINAL_PROMPT=0` y timeout), sin mostrar ventana de consola en Windows vía `CREATE_NO_WINDOW`, diálogos nativos con `rfd 0.18` y lanzamiento seguro de editor externo o terminal con atajos listos para confirmar.
- [src/diff_parser.rs](src/diff_parser.rs), [src/diff_view.rs](src/diff_view.rs) y [src/syntax.rs](src/syntax.rs): parser de diffs unificados a filas side-by-side/unificadas, renderizado virtualizado de tarjetas con sintaxis a color en líneas de contexto (`syntax_*`), y tokenizador multilenguaje sin dependencias externas.
- [src/merge_parser.rs](src/merge_parser.rs) y [src/merge_view.rs](src/merge_view.rs): parser de marcadores de conflicto (2-way y `diff3`) preservando `CRLF`/`LF` y resolvedor interactivo en panel completo con coloreado base (`HEAD` vs entrante), resaltado al pasar el mouse (*hover preview*), edición manual, navegación por conflicto y soporte de conflictos delete/modify o binarios.
- [src/graph_layout.rs](src/graph_layout.rs) y [src/graph_view.rs](src/graph_view.rs): cálculo de carriles DAG y vista vectorial virtualizada (**Grafo**) con curvas Bézier, filtro por alcance (`Todas`, `Solo locales`, `Rama actual`), marcadores rápidos de ramas y acciones directas (`Ver detalle`, `Cambiar`, `Merge`, `Crear rama`, `Nuevo tag`, `Push`/`Eliminar` tag, `Cherry-pick`, `Revertir`, `Rollback`, `Hard Reset`).
- [src/search.rs](src/search.rs): búsqueda híbrida de texto en diffs cargados y en todo el repositorio (`git grep`), motor de exclusión de archivos/patrones (`ExcludeMatcher`) y lector seguro de vista previa de archivos hasta `2 MB`.
- [src/theme.rs](src/theme.rs) y [themes/](themes/README.md): paletas **Dark** y **Light**, **Theme Loader JSON** sin dependencias con herencia parcial y claves `syntax_*`, 6 *Creator Themes* integrados (`Tokyo Night`, `Dracula`, `Nord`, `Catppuccin Mocha`, `Gruvbox Dark`, `Catppuccin Latte`), importación/exportación de plantillas `.json` y cromado nativo de ventana en Windows (`#[cfg(windows)]`).
- [src/i18n.rs](src/i18n.rs): localización sin crates externos (`es`/`en`) con detección automática del idioma del SO (fallback a `en`) y selector manual en Configuración (`AppLanguage::{Auto, Es, En}`).
- [src/icons.rs](src/icons.rs): constantes de iconografía (`TAG`, `CLOUD_UPLOAD`, `GLOBE`, etc.) y registro de la fuente embebida [assets/codicon.ttf](assets/codicon.ttf) (`@vscode/codicons`, ~149 KB, sin dependencias externas).

## 2. Toolchain y compiladores

- **Targets multiplataforma**: `x86_64-pc-windows-gnu` (Windows), `aarch64-apple-darwin` (macOS Apple Silicon) y `x86_64-unknown-linux-gnu` (Linux). Ver [DEPENDENCIAS.md](DEPENDENCIAS.md).
- **Compilador C**: MinGW-W64 `gcc` en Windows (o `clang` en macOS / `gcc` en Linux), utilizado también por `libsqlite3-sys` (`bundled`) para compilar `sqlite3.c` estáticamente dentro del binario.
- **Configuración de Cargo**: [.cargo/config.toml](.cargo/config.toml) define los `rustflags` para enlazar estáticamente `libgcc`, `libstdc++` y `winpthread` en `x86_64-pc-windows-gnu`:
  ```toml
  [target.x86_64-pc-windows-gnu]
  rustflags = ["-C", "link-args=-static-libgcc -static-libstdc++ -Wl,-Bstatic -lwinpthread -Wl,-Bdynamic"]
  ```
- **Regla importante**: nunca colocar `[source.*]` ni `[target.*]` dentro de `Cargo.toml` (pertenecen a `.cargo/config.toml`; en `Cargo.toml` generan warnings). Sin embargo, `[target.'cfg(windows)'.dependencies]` en `Cargo.toml` sí es sintaxis válida del manifiesto.

## 3. Dependencias y modo offline

- **Dependencias principales**: `eframe = "0.31"`, `rusqlite = { version = "0.44", default-features = false, features = ["bundled"] }`, `rfd = "0.18"`, y `raw-window-handle = "0.6"` (solo bajo `cfg(windows)`).
- **Estado de red y caché**: los builds y tests deben funcionar 100% offline con `--offline` usando la caché local de Cargo (`%USERPROFILE%\.cargo\registry` o `~/.cargo/registry`), sin agregar crates innecesarios.

## 4. Convenciones clave del proyecto

- **Base de datos SQLite**: se guarda en `%APPDATA%\git_diff_ui\git_diff_ui.sqlite` (Windows), `~/Library/Application Support/git_diff_ui/git_diff_ui.sqlite` (macOS) o `~/.config/git_diff_ui/git_diff_ui.sqlite` (Linux), con tablas `settings`, `projects` y `git_shortcuts`.
- **Gestión de proyectos 1 a 1**: el usuario agrega repositorios uno por uno (`+ Agregar proyecto`) con alias, etiqueta y color identificativo. No existe escaneo automático de carpetas ni modos paralelos.
- **Sesión e idioma**: `remember_session` (activo por defecto) guarda `last_opened_project_id` al abrir/cerrar; `language` (`Auto` por defecto) detecta el idioma del sistema (`es` o fallback `en`) sin mutar el estado global desde tests paralelos.
- **Editor externo y terminal**: configurables desde `Configuración` (`Ninguno` por defecto en editor; en terminal soporta lanzar atajos globales listos para confirmar con script seguro en base64 y fallback a portapapeles).
- **Operaciones locales y acciones de red opcionales**: todas las operaciones locales (diffs, stage, commit, stash, historial, grafo, resolvedor de conflictos, merge, revert, cherry-pick, tags locales y rollback con respaldo Stash) funcionan sin conexión. Las operaciones remotas (`Fetch`, `Pull`, `Push`, renombrar/eliminar ramas remotas y subir/eliminar tags remotos) están gobernadas por `enable_remote_branch_actions`: se ocultan en la topbar o generan comando fallback para Terminal cuando están desactivadas, y usan `GIT_TERMINAL_PROMPT=0` + timeout si están activadas.

## 5. Convenciones visuales

- [src/ui/](src/ui/) contiene los componentes de egui. Usa `Button` para variantes primary, secondary, ghost, danger, icon y toggle, `segmented` para grupos de opciones, `search_input` para filtros y `badge` o `file_status` para metadatos y estados. Conserva la etiqueta accesible y el foco de teclado de los controles con iconos.
- [src/ui/tokens.rs](src/ui/tokens.rs) define espaciados, radios, alturas y la transición de 120 ms. [src/ui/typography.rs](src/ui/typography.rs) define la jerarquía tipográfica. Usa las fuentes proporcionales y monoespaciadas incluidas en egui y los Codicons registrados en [src/icons.rs](src/icons.rs).
- Los colores semánticos pertenecen a [src/theme.rs](src/theme.rs) y a los JSON documentados en [themes/README.md](themes/README.md). Consume `ThemePalette` y `ui.visuals()` en vistas nuevas. Los temas integrados incluyen Modern Graphite y Modern Silver. El área de trabajo usa `canvas_bg`, los paneles usan `panel_fill` y los diálogos usan `window_fill`.
- Usa `ui::dialog` para ventanas internas y el estilo global para foco, bordes y sombras. Conserva las decoraciones del sistema operativo y las confirmaciones y respaldos de las acciones destructivas.
- Expresa las dimensiones en puntos lógicos de egui. El sidebar pasa a una lista desplegable por debajo de 520 puntos de ancho. Stage y Commit pasa a una ventana interna por debajo de 650 puntos. Permite que los grupos de controles se distribuyan en varias líneas cuando sea necesario.
- Conserva la altura densa y la virtualización de las filas de código, grafo, resultados de búsqueda y archivos preparados. Ejecuta animaciones durante interacción o trabajo activo. Mantén las operaciones de Git, el esquema de SQLite y la resolución de `ToolbarDensity` en sus módulos actuales.

## 6. Comandos de verificación

```bash
cargo fmt --all -- --check
cargo test --offline
cargo build --offline
cargo build --release --offline
```

El ejecutable optimizado se genera en `target/release/GitViewerRust.exe` (Windows) o `target/release/GitViewerRust` (Linux/macOS).
