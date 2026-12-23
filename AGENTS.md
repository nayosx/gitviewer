# AGENTS.md

Guía de contexto rápido para agentes de IA que trabajen en `git_diff_ui`.

## 1. Propósito y arquitectura modular

Aplicación de escritorio en **Rust** (`edition = "2024"`) que funciona como **visor y gestor de repositorios Git**, estructurada en capas y módulos orientados a funcionalidades (`eframe`/`egui 0.31`, `rusqlite 0.44` bundled, `rfd 0.18`):

- [src/main.rs](src/main.rs): punto de entrada delgado (`80` líneas): declaraciones de módulos, lectura inicial de idioma/tamaño, verificación de Git instalado y arranque de `eframe::run_native`.
- [src/app/](src/app/mod.rs): composición global de `GitDiffApp` (`mod.rs`), constantes/enum `MainWorkspaceView` e iconos (`state.rs`), y ciclo `eframe::App` + coordinación de topbar/modales/splash/toast (`runtime.rs`).
- [src/features/](src/features/mod.rs): módulos de funcionalidad con su propio estado, acciones, vistas/modales y parsers puros.
- [src/git/](src/git/mod.rs): motor Git modular con ejecución centralizada (`executor.rs`, `GitError`, `CancelToken`, timeouts, redacción de credenciales y `RepoLockManager` por `git-common-dir`), validación de rutas y escritura atómica (`paths.rs`), modelos (`models.rs`), parsers puros (`parsers.rs`) y operaciones por dominio (`status_diff.rs`, `staging.rs`, `commits.rs`, `branches.rs`, `tags.rs`, `remotes.rs`, `stash.rs`, `merge.rs`).
- [src/jobs/mod.rs](src/jobs/mod.rs): `TaskCoordinator`, `ReadSlot` y `ConcurrencyGate` (cancelación de lecturas obsoletas sin cancelar escrituras, coalescing de `RepoLoad` y seguimiento de acciones por proyecto).
- [src/persistence/](src/persistence/mod.rs): capa SQLite dividida en `paths.rs`, `settings.rs`, `projects.rs`, `shortcuts.rs`, `migration.rs` y `tests.rs` (esquema `settings`, `projects`, `git_shortcuts` y migración legacy).
- [src/platform/](src/platform/mod.rs): integraciones de SO aisladas (`dialogs.rs` con `rfd`, `launcher.rs` para editor/explorador y `terminal.rs` para lanzamiento multiplataforma de terminal y `apply_macos_path`).
- [src/syntax.rs](src/syntax.rs), [src/theme.rs](src/theme.rs), [src/i18n.rs](src/i18n.rs), [src/icons.rs](src/icons.rs) y [src/ui/](src/ui/): tokenizador de sintaxis sin dependencias (con `LexerState` multilínea y caché LRU de 4 MB independiente del tema), temas Dark/Light + JSON Loader (`themes/`), i18n `es`/`en` (`AppLanguage::{Auto, Es, En}`), fuente Codicon embebida ([assets/codicon.ttf](assets/codicon.ttf)) y componentes reutilizables de egui.
- [src/cache.rs](src/cache.rs): `ByteLruCache<K, V>` seguro (sin `unsafe`), O(1), con presupuesto estricto en bytes para cachés de diffs (32 MB), vista previa (8 MB) y tokens de sintaxis (4 MB).

### Mapa de funcionalidades para agentes de IA

| Funcionalidad | Estado y coordinación | Vista / Modales | Parsers / Motor puro |
|---|---|---|---|
| Arranque / Runtime | [src/main.rs](src/main.rs), [src/app/mod.rs](src/app/mod.rs), [src/app/state.rs](src/app/state.rs) | [src/app/runtime.rs](src/app/runtime.rs) | — |
| Workspace / Proyectos | [src/features/workspace/mod.rs](src/features/workspace/mod.rs), [actions.rs](src/features/workspace/actions.rs) | [src/features/workspace/view.rs](src/features/workspace/view.rs) | [src/persistence/projects.rs](src/persistence/projects.rs) |
| Cambios locales / Staging / Discard | [src/features/changes/mod.rs](src/features/changes/mod.rs), [actions.rs](src/features/changes/actions.rs) | [view.rs](src/features/changes/view.rs), [diff_view.rs](src/features/changes/diff_view.rs) | [parser.rs](src/features/changes/parser.rs), [src/git/status_diff.rs](src/git/status_diff.rs), [staging.rs](src/git/staging.rs) |
| Conflictos / Merge / Rebase | [src/features/conflicts/mod.rs](src/features/conflicts/mod.rs), [actions.rs](src/features/conflicts/actions.rs) | [view.rs](src/features/conflicts/view.rs), [modals.rs](src/features/conflicts/modals.rs) | [parser.rs](src/features/conflicts/parser.rs), [src/git/merge.rs](src/git/merge.rs), [src/git/paths.rs](src/git/paths.rs) |
| Grafo DAG de commits | [src/features/graph/mod.rs](src/features/graph/mod.rs), [actions.rs](src/features/graph/actions.rs) | [src/features/graph/view.rs](src/features/graph/view.rs) | [layout.rs](src/features/graph/layout.rs), [src/git/commits.rs](src/git/commits.rs) |
| Búsqueda híbrida y vista previa | [src/features/search/mod.rs](src/features/search/mod.rs), [actions.rs](src/features/search/actions.rs) | [src/features/search/view.rs](src/features/search/view.rs) | [engine.rs](src/features/search/engine.rs), [src/syntax.rs](src/syntax.rs) |
| Historial / Rollback / Revert / Cherry-pick / Stash | [src/features/history/mod.rs](src/features/history/mod.rs), [actions.rs](src/features/history/actions.rs) | [src/features/history/modals.rs](src/features/history/modals.rs) | [src/git/commits.rs](src/git/commits.rs), [src/git/stash.rs](src/git/stash.rs) |
| Ramas / Tags / Remotes / Pull / Push | [src/features/branches/mod.rs](src/features/branches/mod.rs), [actions.rs](src/features/branches/actions.rs) | [src/features/branches/modals.rs](src/features/branches/modals.rs) | [branches.rs](src/git/branches.rs), [tags.rs](src/git/tags.rs), [remotes.rs](src/git/remotes.rs) |
| Configuración y temas | [src/features/settings/mod.rs](src/features/settings/mod.rs), [actions.rs](src/features/settings/actions.rs) | [src/features/settings/modal.rs](src/features/settings/modal.rs) | [src/persistence/settings.rs](src/persistence/settings.rs), [src/theme.rs](src/theme.rs) |
| Atajos globales de Git | [src/features/shortcuts/mod.rs](src/features/shortcuts/mod.rs), [actions.rs](src/features/shortcuts/actions.rs) | [src/features/shortcuts/modal.rs](src/features/shortcuts/modal.rs) | [src/persistence/shortcuts.rs](src/persistence/shortcuts.rs), [src/platform/terminal.rs](src/platform/terminal.rs) |

### Reglas de dependencia

- `features/*` (views/modals) → `features/*/actions` → `git/`, `persistence/`, `platform/`, `jobs/`.
- `git/`, `persistence/`, `jobs/` y los `parser.rs` / `layout.rs` / `engine.rs` **no dependen de `egui`/`eframe`**.
- `git/` **no depende de `rfd`** ni de lanzadores de SO (`platform/dialogs.rs`, `platform/launcher.rs`, `platform/terminal.rs`).
- Evitar `use super::*;` en código de producción (permitido solo en `#[cfg(test)]`).
- Visibilidad mínima por defecto (`pub(crate)` solo para contratos internos compartidos).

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

## 6. Convenciones de rendimiento (Etapas 3 y 3.1)

- **Carga diferida obligatoria**: al abrir/recargar un repositorio usar `get_working_summary_with_cancel` (`status --porcelain=v2 --branch -uall -z` + `--numstat -M -C -z`) y `DiffFileMeta`. No cargar cuerpos completos de todos los diffs ni leer archivos untracked al abrir; usar `spawn_diff_batch_load` por lotes bajo demanda según el viewport (`DiffLoadState::{NotLoaded, Queued, Loading, Loaded, TooLarge, Binary, Empty, Error}`). Preservar `DiffFileMeta.old_path` únicamente en la entrada `R`/`C` (p. ej. staged en `RM`) y enviar `old_path` + `file_path` deduplicados al pedir el lote.
- **Parseo de rutas Git**: reutilizar `unescape_git_c_path`, `parse_diff_git_header_paths` y `parse_diff_file_header_path` (`src/features/changes/parser.rs`) para rutas con espacios, tabulador final, comillas o UTF-8 octal. Nunca clasificar como `Empty` un diff no vacío que no pudo asociarse a su archivo.
- **Representación canónica**: mantener `FileDiff` con buffer `arena: String` único, `CanonicalLine`, `SbsRowRef` y `old_path: Option<String>`. Calcular segmentos inline solo bajo demanda con `compute_inline_segments_borrowed` (omitir líneas `> 4,096 B` sin truncar contenido).
- **Cachés con presupuesto en bytes y anti-thrashing**: usar `ByteLruCache::insert_tracked` (`src/cache.rs`), incluyendo `(project_id, generation, ...)` en la clave e invalidando de forma conservadora ante mutaciones Git o cambios de `-w`. Tratar `CacheInsertOutcome::RejectedOversize` como error explícito (o `active_preview_fallback` en vista previa) y registrar claves expulsadas en `cache_evicted_keys` para evitar bucles de recarga automática.
- **Búsqueda `DiffOnly` completa**: `search_in_working_diffs_streaming` debe examinar todos los cambios mediante `GitExecutor::run_streaming_lines_with_truncation` (`4 MB`/línea, preservando el byte 0 de la línea siguiente) y lectura en streaming de untracked (hasta `16 MB`), reportando `incomplete_notice` o `cancelled` de forma explícita.
- **Paginación del grafo**: `get_commit_graph_log_page` usa `GraphRefSnapshot` (`show-ref --head`, FNV-1a 64-bit por `GraphBranchScope`); si cambian refs con `skip > 0`, recarga desde `skip = 0` (`invalidated_reset = true`) para evitar commits duplicados u omitidos.
- **Instrumentación opcional**: las métricas de procesos Git viven tras `#[cfg(any(test, feature = "perf-metrics"))]` (`Cargo.toml`); mantenerlas desactivadas por defecto en releases normales. Ver [PERFORMANCE.md](PERFORMANCE.md).

## 7. Comandos de verificación y CI

El repositorio cuenta con un workflow de CI independiente en [.github/workflows/ci.yml](.github/workflows/ci.yml) para Linux, macOS y Windows (`x86_64-pc-windows-gnu`), además de mantener **0 errores y 0 warnings** en `cargo clippy --all-targets -- -D warnings`.

```bash
cargo fmt --all -- --check
cargo check --offline --locked
cargo clippy --offline --all-targets -- -D warnings
cargo test --offline --locked
cargo build --offline --locked
cargo build --release --offline --locked
```

El ejecutable optimizado se genera en `target/release/GitViewerRust.exe` (Windows) o `target/release/GitViewerRust` (Linux/macOS).
