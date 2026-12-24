# STAGE_4_DESIGN.md — GitViewerRust Etapa 4.0: Análisis y Diseño Arquitectónico

Documento de auditoría técnica y diseño arquitectónico para incorporar **sesiones de revisión de código** en **GitViewerRust** (`git_diff_ui`).

> **Alcance:** Documento de diseño actualizado al cierre de la **Etapa 4.1.2** (identidad de contexto y fingerprinting sin filtros externos), como base técnica para iniciar **Etapa 4.1.3** (persistencia SQLite WAL).

### Leyenda de clasificación epistémica

A lo largo del documento se distinguen explícitamente cinco categorías:

- **`[Hecho comprobado]`**: dato verificado directamente en el código fuente, configuración o historial Git del repositorio.
- **`[Medición realizada]`**: resultado ejecutado en este entorno (hardware, SO y toolchain indicados en §2).
- **`[Propuesta arquitectónica]`**: diseño recomendado para la futura Etapa 4.1.
- **`[Suposición]`**: hipótesis explícita sujeta a validación durante implementación o pruebas en escritorio real.
- **`[Decisión pendiente de aprobación]`**: alternativa de diseño que requiere confirmación antes de iniciar la Etapa 4.1.

---

## 1. Resumen ejecutivo

- **`[Hecho comprobado]`** GitViewerRust ya posee una base modular limpia y estabilizada tras las Etapas 1–3.1: `git status --porcelain=v2 --branch -uall -z` se ejecuta en cada carga de repositorio (`src/git/status_diff.rs:298-315`), `rusqlite 0.44` (`bundled`, modo WAL) ya está compilado y abierto durante toda la sesión (`src/persistence/mod.rs:29-46`), `TaskCoordinator` coordina lecturas cancelables con `ConcurrencyGate` y `CancelToken` (`src/jobs/mod.rs`), `ByteLruCache` acota cachés por bytes (`src/cache.rs:29`), y `src/git/paths.rs` implementa contención segura de rutas, validación de symlinks y escritura atómica (`atomic_write_file`).
- **`[Medición realizada]`** El cierre de la Etapa 3.1 está validado en macOS (`aarch64-apple-darwin`): `cargo fmt --all -- --check`, `cargo check --offline --locked`, `cargo clippy --offline --all-targets -- -D warnings` (**0 errores, 0 warnings**) y `cargo test --offline --locked` (**127 passed, 0 failed, 2 ignored**, incluyendo las 13 regresiones obligatorias). El binario `release` ocupa **8,297,488 bytes (7.9 MiB)**.
- **`[Propuesta arquitectónica]`** Para el MVP de sesiones de revisión de código se aprueba e implementa incrementalmente:
  1. **Módulo aislado** `src/features/review/` (`model.rs` en 4.1.1; `fingerprint.rs`, `actions.rs` en 4.1.2/4.1.4), sin dependencia de `egui`, `rusqlite` ni `src/git/` en `model.rs`.
  2. **Identidad de contenido completa y fail-safe**: la huella (`ContentFingerprint`) incluye `head_blob_oid`, **`index_blob_oid`**, `worktree_content` (`WorktreeContentIdentity`), modos (`head_mode`, `index_mode`, `worktree_mode`), `change_kind`, `original_path` y `target_scope` (`CombinedWorkingTree`, `StagedOnly`, `UnstagedOnly`), junto con validación de snapshot visualizado (`viewed_fingerprint`) y `session_epoch`. Ante incertidumbre → `Outdated`.
  3. **Hashing sin criptografía manual**: **no** se implementa SHA-1 ni SHA-256 manual. Tier 0 reutiliza los OIDs de `porcelain=v2` (`<hH>`, `<hI>`); Tier 1 utiliza **`git hash-object --no-filters --stdin-paths`** en lotes de solo lectura (sin `-w`, `GitOpKind::Read`, `GIT_OPTIONAL_LOCKS=0`), evitando ejecuciones adicionales de filtros clean externos, con soporte nativo para SHA-1, SHA-256 y `unborn HEAD`, y **cero dependencias nuevas**.
  4. **Persistencia reutilizando SQLite WAL existente** (`src/persistence/reviews.rs` con tablas `review_sessions` y `review_files`), con `PRAGMA foreign_keys = ON`, cola FIFO de escritura asíncrona, protección explícita de la sesión activa durante poda, `session_epoch` anti-resurrección y flush de cierre acotado (≤ `500 ms`).
  5. **Integración mínima en egui** dentro de la vista `Changes` existente (`render_diff_toolbar`, `render_working_tab`, `FileHeader` y `render_files_modal`), manteniendo el estado expandido/colapsado de tarjetas, usando un filtro segmentado compacto y reutilizando `ThemePalette` y `src/ui/*` sin nuevos temas, colores ni pantallas.
- **Veredicto:** **APROBADO (condicionado)** — H-1 corregido antes de 4.1.1; modelo de dominio 4.1.1 completado y detenido antes de 4.1.2.

---

## 2. Estado actual del proyecto y commit analizado

### 2.1 Identificación del repositorio y entorno

- **`[Hecho comprobado]`** **Commit analizado:** `7ed68845b639b9cd1f08ba23f37801cb354ed90b` (`HEAD -> main`, tag `v1.16.20-release`).
- **`[Hecho comprobado]`** **Crate / versión:** `git_diff_ui` (`GitViewerRust`) `1.16.20+2026`, Rust `edition = "2024"`.
- **`[Hecho comprobado]`** **Commits posteriores al cierre de Etapa 3.1 (`60ed03a`):**
  - `e054329` — `feat(ui): update light theme, graph lanes, scroll`
  - `7ed6884` — `feat(ui): redesign search, toolbar, add GH CLI`
- **`[Medición realizada]`** **Hardware y toolchain locales:**
  - Hardware: Apple M2 (8 núcleos), `17,179,869,184` bytes de RAM (16 GB).
  - SO: macOS `26.5.2` (Build `25F84`), `aarch64-apple-darwin`.
  - Rust: `rustc 1.100.1 (20ddd0171 2026-11-25)` / `cargo 1.100.1 (3acc79c0c 2026-11-05)`.
  - Git CLI: `git version 2.50.1 (Apple Git-155)`.
- **`[Hecho comprobado]`** **Dependencias (`Cargo.toml:13-19`):** `eframe = "0.31"`, `rusqlite = { version = "0.44", default-features = false, features = ["bundled"] }`, `rfd = "0.18"`, y `raw-window-handle = "0.6"` (solo `cfg(windows)`). No existen `serde`, `serde_json` ni `toml`.

### 2.2 Auditoría de los subsistemas actuales

| Aspecto | Estado real comprobado `[Hecho comprobado]` | Referencias | Reutilizable en Etapa 4 |
|---|---|---|---|
| **Arquitectura general** | Capas claras: `app/`, `features/*`, `git/`, `persistence/`, `platform/`, `jobs/`, `cache.rs`, `ui/`, `syntax.rs`, `theme.rs`, `i18n.rs`, `icons.rs`. | `src/main.rs:1-94` | Sí — patrón exacto para `features/review/` y `persistence/reviews.rs`. |
| **Organización de módulos** | 9 módulos en `src/features/` (`branches`, `changes`, `conflicts`, `graph`, `history`, `search`, `settings`, `shortcuts`, `workspace`). Regla: `git/`, `persistence/`, `jobs/` y parsers no dependen de `egui`. | `src/features/mod.rs:1-9`, `AGENTS.md` | Sí — seguir misma convención y visibilidad `pub(crate)`. |
| **Gestión de estado** | Estado global compuesto en `GitDiffApp`; cada funcionalidad encapsula su propio struct (`ChangesState`, `StagingState`, `WorkspaceState`, `ConflictState`, `GraphState`, `SearchState`, etc.). | `src/app/mod.rs:29-98` | Sí — añadir `review: ReviewState` en `GitDiffApp`. |
| **Flujo de actualización egui** | `eframe::App::update` drena todos los canales `mpsc` al inicio del frame, calcula `next_wake`, procesa atajos globales, evalúa auto-refresh por foco, renderiza paneles/modales/toast y limpia `pending_scroll_to_file` al final. | `src/app/runtime.rs:18-277` | Sí — añadir `self.drain_review_tasks(ctx)` y flush de persistencia en `on_exit` (`:280`). |
| **Repositorios activos** | Gestionados vía `WorkspaceState::selected_project_id`, `select_project` y `clear_active_project`. Comprueba `.join(".git").exists()` (válido para repos normales y worktrees enlazados donde `.git` es un archivo). | `src/features/workspace/actions.rs:40, 100-294`, `src/git/status_diff.rs:32` | Sí — enganchar carga/limpieza/cancelación de revisión en cambio de proyecto. |
| **Ramas y worktrees** | `resolve_git_dir` resuelve `.git` archivo/directorio; `resolve_canonical_common_dir` y `lock_repo_write` serializan escrituras por `--git-common-dir` canónico (caché acotada a 256 entradas). | `src/git/merge.rs:19-34`, `src/git/executor.rs:1111-1165` | Sí — patrón exacto para identificar `(worktree_root, repo_common_dir)`. |
| **Detección de modificaciones externas** | Dos mecanismos: (1) auto-refresh al recuperar foco con cooldown de `2,500 ms` + refresh manual (`F5`/`Cmd+R`); (2) `FileFingerprint { len, modified, content_hash (FNV-1a 64-bit) }` usado al guardar conflictos. **No existe filesystem watcher daemon.** | `src/app/runtime.rs:205-228`, `src/git/paths.rs:418-445`, `src/git/merge.rs:195-205` | Parcial — reutilizar el refresh por foco/manual; **no** usar FNV-1a solo como identidad de revisión (ver §6.3). |
| **Cambios staged / unstaged / untracked** | `get_working_summary_with_cancel` ejecuta `status --porcelain=v2 --branch -uall -z` + `--numstat -M -C -z` en paralelo. `working_files` tiene 1 entrada por ruta; `working_file_metas` emite hasta 2 tarjetas para `MM`/`AM`/`RM`. | `src/git/status_diff.rs:298-434`, `src/features/changes/parser.rs:307-395` | Sí — extender el parseo para conservar `# branch.oid`, `<hH>`, `<hI>` y `<mW>`. |
| **Procesamiento de diffs** | Carga diferida híbrida (`<= 12` archivos eager, resto por lotes bajo demanda de máx. 32 rutas / 16 KB args según viewport). Representación canónica `FileDiff` con `arena: String` y `u32` offsets. | `src/features/changes/actions.rs:661-749`, `src/git/status_diff.rs:473-539`, `src/features/changes/parser.rs:101-293` | Sí — independiente de la revisión; la revisión no requiere cargar diffs completos. |
| **Identificación de archivos** | `WorkingFile { status, path, old_path, index_status, worktree_status }` + `DiffFileMeta { file_path, old_path, is_staged, ... }`. `show_staged_feature` viene en `false` por defecto. | `src/git/models.rs:4-40`, `src/persistence/settings.rs:527` | Sí — la unidad de revisión será `file_path` relativo normalizado, independiente de `show_staged_feature`. |
| **Cachés e invalidación** | `ByteLruCache<K, V>` O(1) con presupuesto en bytes: diffs `32 MB`, preview `8 MB`, sintaxis `4 MB`. `diff_generation` invalida cachés de forma conservadora en cada `drain_repo_loads`; `cache_evicted_keys` evita *thrashing*. | `src/cache.rs:29`, `src/features/changes/mod.rs:15, 102`, `src/features/changes/actions.rs:1461-1474` | Sí — reutilizar `FilteredIndicesCacheKey` y el patrón de `generation`; **no** invalidar revisión al cambiar `diff_generation` por `-w` o recargas sin cambios reales. |
| **Persistencia** | SQLite en modo `WAL` (`synchronous = NORMAL`, `busy_timeout = 5000`) en `app_data_dir()/git_diff_ui.sqlite`. Tablas: `settings`, `projects`, `git_shortcuts`. | `src/persistence/mod.rs:29-87`, `src/persistence/paths.rs:45-95` | Sí — reutilizable directamente para `review_sessions` y `review_files` (ver §10). |
| **Tareas asíncronas y cancelación** | `TaskCoordinator` gestiona `ReadSlot`, `ConcurrencyGate(6)`, coalescing de `RepoLoad` y acciones mutantes exclusivas por proyecto. `CancelToken` + `process_group(0)` / `-KILL -<pgid>` en Unix. | `src/jobs/mod.rs:8-247`, `src/git/executor.rs:167-182, 419-431, 610-614` | Sí — añadir `ReadSlot::ReviewVerify` y reutilizar `CancelToken` + `read_gate()`. |
| **Comunicación worker ↔ UI** | Canales `std::sync::mpsc::channel` por subsistema + `ctx.request_repaint()`, drenados con `try_recv()` al inicio de `update()`. | `src/app/mod.rs:79-87`, `src/app/runtime.rs:42-56` | Sí — mismo patrón sin hilos demonio permanentes. |
| **Componentes reutilizables UI** | `ui::Button` (primary/secondary/ghost/danger/icon/toggle), `ui::segmented`, `ui::badge`, `ui::count_badge`, `ui::file_status`, `ui::dialog`, `ui::search_input_with_icon`, `icons` (Codicon embebido), `ThemePalette`. | `src/ui/mod.rs:1-34`, `src/ui/badges.rs`, `src/ui/buttons.rs`, `src/icons.rs`, `src/theme.rs` | Sí — cobertura visual completa sin tocar temas ni tokens. |
| **Pruebas y benchmarks** | `src/stage1_tests.rs`, `src/stage3_tests.rs` (con `TempDirGuard`), `src/perf_baseline.rs` (`perf_baseline_suite` y `stage3_benchmark_suite`), `src/git/tests.rs`, `src/persistence/tests.rs`. | `src/stage3_tests.rs:25-48`, `src/perf_baseline.rs:1-250` | Sí — reutilizar `TempDirGuard`, `Database::open_in_memory()` y suites de benchmark. |

---

## 3. Validación del cierre de las etapas anteriores (Etapa 3.1)

### 3.1 Verificaciones ejecutadas

| Verificación | Resultado `[Medición realizada]` / `[Hecho comprobado]` |
|---|---|
| `cargo fmt --all -- --check` | **PASS** (exit 0, sin diferencias de formato) |
| `cargo check --offline --locked` | **PASS** (`0.46s`, 0 warnings) |
| `cargo clippy --offline --all-targets -- -D warnings` | **PASS** (`No issues found`, 0 errores, 0 warnings) |
| `cargo test --offline --locked` | **PASS** (**127 passed, 0 failed, 2 ignored**, `2.46s`) |
| 13 pruebas de regresión Etapa 3.1 (`regression_01`..`regression_13`) | **PASS** (todas incluidas y en verde en `src/stage3_tests.rs:383-890`) |
| Consistencia de grafo de commits (`GraphRefSnapshot` / `show-ref --head`) | **PASS** (`regression_10_graph_pagination_invalidates_cleanly_on_ref_change` en verde) |
| Límites de memoria en streaming (`4 MB`/línea, `16 MB` untracked, `ByteLruCache`) | **PASS** (`regression_05`..`regression_09` en verde) |
| Integración continua (`.github/workflows/ci.yml:1-80`) | **`[Hecho comprobado]`** Definidos los 3 jobs (`ci-linux`, `ci-macos`, `ci-windows` con target `x86_64-pc-windows-gnu`), todos con `cargo check --locked`, `clippy --all-targets -- -D warnings`, `cargo test --locked` y `cargo build --release --locked`. **Limitación local:** solo se ejecutó compilación/tests en macOS (`aarch64-apple-darwin`). |

### 3.2 Hallazgos pendientes detectados durante la auditoría

Estado actualizado tras la corrección obligatoria previa a 4.1.1:

| ID | Severidad | Descripción `[Hecho comprobado]` | Ubicación | Estado |
|---|---|---|---|---|
| **H-1** | **Media** | **Falta de máquina de estados por sección y rango de hunk al reconocer `+++ ` / `--- `:** Tanto `parse_side_by_side_diff` como `search_in_working_diffs_streaming` evaluaban `+++ `/`--- ` dentro de hunks activos. | `src/features/changes/parser.rs`, `src/features/search/engine.rs` | **CORREGIDO (pre-4.1.1)** con `HunkRange` + `DiffParseSection::{FileHeader, InHunk, BetweenHunks}` y regresión real multi-hunk/multi-archivo en `src/stage3_tests.rs`. |
| **H-2** | **Baja** | **Parser de encabezado de hunk duplicado:** `parse_hunk_header` vs. `parse_diff_hunk_start`. | `src/features/changes/parser.rs`, `src/features/search/engine.rs` | Unificado en `parse_hunk_range` como consecuencia directa de H-1. |
| **H-3** | **Baja** | **Tope temporal de lectura en untracked durante búsqueda streaming:** `search_in_working_diffs_streaming` llama `reader.read_until(b'\n', &mut line_buf)` antes de truncar a `SEARCH_MAX_STREAM_LINE_BYTES` (4 MB). En un archivo untracked de una sola línea y 16 MB, el buffer temporal alcanza hasta `MAX_UNTRACKED_SEARCH_BYTES` (16 MB) antes de truncar. Sigue estrictamente acotado. | `src/features/search/engine.rs` | Diferido (no bloqueante). |
| **H-4** | **Baja** | **Llamada síncrona a Git en hilo de UI (preexistente):** al activar el checkbox `--amend` con el mensaje vacío, `render_staged_panel` invoca `git::get_last_commit_message` directamente en el hilo de interfaz. | `src/features/changes/view.rs:888` | Diferido (no bloqueante; no repetir en Etapa 4). |
| **H-5** | **Oportunidad** | **Metadatos ya emitidos por Git y descartados:** `parse_porcelain_v2_z` ignora `# branch.oid`, `<mH>`, `<mI>`, `<mW>`, `<hH>` y `<hI>`, que ya llegan en la salida de `git status --porcelain=v2 --branch -uall -z`. | `src/git/parsers.rs:217-347` | Se aprovechará en **Etapa 4.1.2**. |

**Nota de CI:** `.github/workflows/ci.yml:1-80` configura `ci-linux`, `ci-macos` y `ci-windows` (`x86_64-pc-windows-gnu`), pero los resultados remotos de ejecuciones de GitHub Actions **no son consultables** en este entorno offline/sandbox (`gh` sin acceso a `~/.config/gh/config.yml` ni red). Se diferencia explícitamente configuración de CI respecto a ejecuciones verificadas.

---

## 4. Inventario de componentes reutilizables

| Componente actual | Archivo | Uso directo en Etapa 4 | Justificación para no reemplazarlo |
|---|---|---|---|
| `get_working_summary_with_cancel` + `parse_porcelain_v2_z` | `src/git/status_diff.rs:298`, `src/git/parsers.rs:217` | Retener `head_oid`, `head_blob_oid`, `index_blob_oid`, `worktree_mode` | Ya se ejecuta en cada carga/refresh; 0 spawns Git adicionales. |
| `resolve_canonical_common_dir` y `resolve_git_dir` | `src/git/executor.rs:1111`, `src/git/merge.rs:19` | Obtener `(worktree_root, repo_common_dir)` canónicos | Probado con repos normales y worktrees enlazados. |
| `validate_relative_path` y `resolve_existing_repo_file_with_root` | `src/git/paths.rs:98-261` | Lectura segura y contenida al calcular hashes del working tree | Evita traversal, acceso a `.git/` y escape por symlinks. |
| `TaskCoordinator`, `ReadSlot`, `ConcurrencyGate`, `CancelToken` | `src/jobs/mod.rs:8-247`, `src/git/executor.rs:167` | Añadir `ReadSlot::ReviewVerify` para verificación/hashing asíncrono cancelable | Sin hilos permanentes en reposo; evita resultados obsoletos tras cambio de repo. |
| `Database` (SQLite WAL) + `app_data_dir()` | `src/persistence/mod.rs:29-87`, `src/persistence/paths.rs:45-95` | Añadir `src/persistence/reviews.rs` (`review_sessions`, `review_files`) | Ya está compilado, abierto y probado; multiplataforma y seguro ante múltiples instancias. |
| `atomic_write_file` | `src/git/paths.rs:492` | Disponible si se aprobase la alternativa JSON (§6.4 / §17) | Ya maneja `sync_all`, permisos y `MoveFileExW` en Windows. |
| `FilteredIndicesCacheKey` + `filtered_diff_indices` | `src/features/changes/mod.rs:80`, `actions.rs:854` | Extender con `review_filter` y `review_generation` | Mantiene el filtrado O(1) cacheado sin recalcular por frame. |
| `pending_scroll_to_file` y lógica de salto | `src/features/changes/mod.rs:95`, `view.rs:1003`, `diff_view.rs:754` | Navegación al **siguiente archivo pendiente** | Reutiliza el mismo mecanismo de `Ver todos` y `TextSearch`. |
| `ui::badge`, `ui::Button`, `ui::segmented`, `ui::dialog`, `icons::*`, `ThemePalette` | `src/ui/*`, `src/icons.rs`, `src/theme.rs` | Badges de estado, filtro, barra de progreso y modal de confirmación de reset | Coherencia visual nativa en Light/Dark y temas JSON personalizados. |
| Auto-refresh al recuperar foco | `src/app/runtime.rs:205-228` | Dispara reconciliación de archivos revisados cuando un agente IA edita en segundo plano | Evita complejidad, FDs y CPU de un watcher de sistema de archivos. |
| `TempDirGuard`, `Database::open_in_memory()`, `perf_baseline` | `src/stage3_tests.rs:25`, `src/persistence/mod.rs:48`, `src/perf_baseline.rs` | Infraestructura para pruebas de integración, persistencia y benchmarks de 1,000 archivos | Ya probada y reproducible offline. |

---

## 5. Hallazgos técnicos respaldados por referencias a archivos y líneas de código

1. **`[Hecho comprobado]` `parse_porcelain_v2_z` descarta OIDs y modos ya disponibles:** En `src/git/parsers.rs:273-314` las ramas `"1 "` y `"2 "` consumen 6 y 7 campos intermedios (`_ = parts.next()`) descartando `<mH>`, `<mI>`, `<mW>`, `<hH>` y `<hI>`. En `:269` también se descarta `# branch.oid`.
2. **`[Hecho comprobado]` Dualidad `working_files` vs. `working_file_metas`:** Un archivo con cambios staged y unstaged simultáneos (`MM`, `AM`, `RM`) tiene 1 entrada en `WorkingSummary::files` (`src/git/parsers.rs:273-314`) pero 2 tarjetas `DiffFileMeta` en `build_meta_from_working_summary` (`src/features/changes/parser.rs:307-395`). Esto favorece rastrear el estado de revisión **por `file_path` relativo**, no por tarjeta `(is_staged, file_path)`.
3. **`[Hecho comprobado]` `show_staged_feature` está desactivado por defecto:** `src/persistence/settings.rs:527` define `show_staged_feature: false`. El MVP de revisión no debe depender del panel de staging ni de mostrar tarjetas staged separadas.
4. **`[Hecho comprobado]` Soporte previo para worktrees enlazados:** `validate_single_repo` (`src/git/status_diff.rs:32`) y `reload_projects`/`select_project` (`src/features/workspace/actions.rs:40, 206`) verifican `.join(".git").exists()`, lo cual acepta tanto directorios `.git/` como archivos `.git` de worktrees. Además, `resolve_canonical_common_dir` (`src/git/executor.rs:1111`) ya resuelve `--git-common-dir`.
5. **`[Hecho comprobado]` `FileFingerprint` existente no sirve solo para revisión:** `src/git/paths.rs:418-445` usa FNV-1a 64-bit y `fs::read(path)` completo en memoria. Para sesiones de revisión necesitamos (a) compatibilidad con los Blob OID de Git (`<hI>`) para sobrevivir a `stage`/`unstage`, y (b) lectura en streaming acotada para no cargar archivos grandes completos en RAM.
6. **`[Hecho comprobado]` H-1 en parsers de diff:** `src/features/changes/parser.rs:857, 868` y `src/features/search/engine.rs:944, 962` carecen de guarda `in_hunk: bool`.
7. **`[Hecho comprobado]` H-2 duplicación de hunk header parser:** `src/features/changes/parser.rs:963` vs. `src/features/search/engine.rs:784`.
8. **`[Hecho comprobado]` H-3 `read_until` previo al truncado:** `src/features/search/engine.rs:1163`.
9. **`[Hecho comprobado]` H-4 Git síncrono en UI:** `src/features/changes/view.rs:888`.
10. **`[Hecho comprobado]` Limpieza de `pending_scroll_to_file` por frame:** `src/app/runtime.rs:250, 276` consume `pending_scroll_to_file = None` al final de cada `update()`. El botón **"Siguiente pendiente"** encaja exactamente en este contrato.
11. **`[Hecho comprobado]` Cero librerías JSON/TOML externas:** `Cargo.toml:13-19` no incluye `serde`, `serde_json` ni `toml`. Reutilizar SQLite evita tanto nuevas dependencias como mantener un parser JSON/TOML manual para estado mutable.

---

## 6. Alternativas arquitectónicas evaluadas

### 6.1 Ubicación modular `[Propuesta arquitectónica]`

| Alternativa | Ventajas | Desventajas | Veredicto |
|---|---|---|---|
| **A. Dentro de `src/features/changes/`** | Menos archivos nuevos. | Infla `ChangesState` (ya >200 líneas) y acopla revisión con cache/render de diffs. | Descartada |
| **B. Módulo independiente `src/features/review/`** | Respeta la arquitectura por funcionalidades del repo; `model.rs` y `fingerprint.rs` puros y testeables sin `egui`; acoplamiento mínimo en `changes/`. | Requiere declarar `pub(crate) mod review;` y cablear 4 puntos pequeños. | **Seleccionada** |

### 6.2 Granularidad del archivo revisado `[Propuesta arquitectónica]`

| Alternativa | Ventajas | Desventajas | Veredicto |
|---|---|---|---|
| **A. Por tarjeta `(is_staged, file_path)`** | Coincide 1:1 con `DiffFileMeta`. | Duplica trabajo en archivos `MM`/`RM`, pierde estado al hacer `stage`/`unstage`, y resulta confusa cuando `show_staged_feature = false`. | Descartada |
| **B. Por `file_path` relativo (cambio efectivo `HEAD -> Worktree`)** | Independiente de `show_staged_feature`, sobrevive a `stage`/`unstage` del mismo contenido, coincide con el modelo mental del desarrollador revisando trabajo de IA. | En archivos `MM` ambas tarjetas reflejan el estado efectivo del mismo archivo (más claro y predecible). | **Seleccionada** |

### 6.3 Estrategia definitiva de fingerprinting (implementada en Etapa 4.1.2)

**Decisión definitiva:** **No** se implementa SHA-1 ni SHA-256 manual y **no** se agregan dependencias. Se aplica una estrategia en dos niveles de solo lectura:

- **Tier 0 (`porcelain=v2`, 0 spawns extra):**
  - Reutiliza `# branch.oid`, `<mH>`, `<mI>`, `<mW>`, `<hH>`, `<hI>`, `<sub>` y `<X><score>` ya emitidos por `git status --porcelain=v2 --branch -uall -z`.
  - Diferencia explícitamente `GitMetaField::{Present(T), Absent, Unknown}` y `BranchHeadState::{Branch, Detached, Unborn, Unknown}`.
  - Cubre archivos eliminados (`Absent`), conflictos (`Conflicted`), metadatos incompletos (`Unverifiable`) y archivos staged-only bajo `Tier0Preferred` (`WorktreeContentIdentity::GitIndexOid`).
- **Tier 1 (`git hash-object --no-filters`, lotes de solo lectura, sin `-w`):**
  - **Motivo crítico de `--no-filters`:** se comprobó empíricamente que `git hash-object --stdin-paths` **sin `-w` todavía ejecuta filtros clean externos**. Por ello, toda invocación usa explícitamente `--no-filters` con `GitOpKind::Read` y `GIT_OPTIONAL_LOCKS=0`.
  - **Hallazgo real adicional (prueba `s4_external_clean_filter_is_never_executed_by_fingerprinting`):** el propio `git status --porcelain=v2` de Git evalúa filtros clean configurados en el repositorio sobre archivos modificados; `--no-filters` garantiza que la operación de **fingerprinting** no introduce ejecuciones adicionales de filtros externos.
  - **Distinción tipada de representaciones (`WorktreeContentIdentity`):**
    - `Absent`: archivo ausente legítimamente en working tree (`D` o borrado).
    - `GitIndexOid(oid)`: OID del objeto almacenado por Git en el índice (`<hI>`). **Nunca** se equipara implícitamente con `RawBlobOid`.
    - `RawBlobOid(oid)`: huella de bytes crudos en disco (`git hash-object --no-filters --stdin-paths` o streaming `--stdin`).
    - `SymlinkTargetOid(oid)`: huella del target literal de un symlink (`fs::read_link`, sin seguir fuera del repo).
    - `SubmoduleCommitOid(oid)`: commit `HEAD` de un submódulo limpio (si está sucio → `Unverifiable`).
    - `Unverifiable`: error, archivo conflictivo, metadatos incompletos, cambio concurrente durante lectura o archivo `> 256 MB`.
  - **Rutas y límites seguros:**
    - Lotes acotados (`64` rutas / `16 KB` de stdin) con verificación 1:1 del número y formato de OIDs y fallback por archivo ante error en el lote.
    - Rutas con `\n`, `\r`, `"` o `\` usan streaming por archivo (`64 KB` buffer) hacia `git hash-object --no-filters --stdin` con **límite de bytes en vuelo** (`max_auto_hash_bytes = 256 MB`), `CancelToken` y timeout (`30 s`).
    - Re-comprobación `before_stat == after_stat` (`len`, `modified`, Unix `dev`/`ino`/`ctime`) para detectar y descartar lecturas afectadas por modificaciones concurrentes.
  - **Contenido crudo vs. normalizado vs. diff visible:** si `core.autocrlf=true` o un filtro clean transforma el contenido al hacer `git add`, `index_blob_oid != RawBlobOid` → `is_unsplit() == false` → **`Outdated`** conservadoramente (nunca falso `Reviewed`).
  - **Pistas de `stat`:** jamás se usan como garantía absoluta de identidad de contenido; solo se usan para detectar cambios concurrentes durante el hashing (`before_stat != after_stat`).

### 6.4 Motor de persistencia

| Alternativa | Ventajas | Desventajas | Veredicto |
|---|---|---|---|
| **A. Reutilizar SQLite WAL (`src/persistence/reviews.rs` en `git_diff_ui.sqlite`)** | 0 dependencias nuevas; BD ya abierta y compilada; transacciones ACID; concurrencia multi-instancia nativa (`WAL` + `busy_timeout = 5000`); `UPSERT` por fila en O(1); consultas/limpieza TTL triviales. | Comparte archivo `.sqlite` con `settings`/`projects` (mitigado aislando errores de tablas de revisión y usando `Connection` separada en hilo escritor o escritura rápida serializada). | **Seleccionada `[Propuesta arquitectónica]`** |
| **B. Archivos JSON atómicos por worktree (`app_data_dir()/reviews/<hash>.json`)** | Aislamiento físico total de `git_diff_ui.sqlite`; reutiliza `atomic_write_file`. | Sin `serde_json` requiere ~300 LOC de parser/serializador manual; reescritura completa del archivo en cada clic; carrera *last-writer-wins* entre dos instancias abiertas sobre el mismo repo. | Alternativa viable (`[Decisión pendiente de aprobación]`) |
| **C. TOML** | Legible por humanos. | No existe parser TOML en el proyecto ni en `Cargo.toml`. | Descartada |

---

## 7. Arquitectura recomendada `[Propuesta arquitectónica]`

### 7.1 Estructura de módulos y reglas de dependencia

```text
src/
  features/
    review/
      mod.rs          # ReviewState (estado UI en memoria, canales mpsc, caches)
      model.rs        # Tipos puros de dominio, transiciones y progreso (SIN egui)
      fingerprint.rs  # RepoIdentity, RepoIdentityCache, contratos snapshot, Tier 0/1 `--no-filters` (SIN egui)
      actions.rs      # Coordinación con GitDiffApp, TaskCoordinator y persistencia
  persistence/
    reviews.rs        # Esquema SQLite review_sessions / review_files, load/upsert/prune
```

**Reglas de dependencia respetadas (conforme a `AGENTS.md`):**
- `features/changes/{view,diff_view}.rs` → `features/review/actions.rs` → `features/review/{model,fingerprint}.rs`, `persistence/reviews.rs`, `jobs/`.
- `features/review/model.rs`, `features/review/fingerprint.rs` y `persistence/reviews.rs` **no dependen de `egui` ni `eframe`**.
- `src/git/` **no importa** `features/review/` ni conoce el concepto de "revisión"; solo expone los metadatos Git que ya produce `porcelain=v2`.
- **Ninguna operación de revisión ejecuta mutaciones Git** (`add`, `reset`, `commit`, `stash`, `checkout`, ni escrituras en el repo o `.git/`).

### 7.2 Flujo de eventos y concurrencia

1. **Carga / refresh de repositorio (`RepoLoad`):**
   - `get_working_summary_with_cancel` devuelve `WorkingSummary` enriquecido con `head_oid`, `head_blob_oid`, `index_blob_oid`, `worktree_mode` (0 spawns Git extra).
   - Se resuelve una vez por proyecto (cacheado en memoria) `(worktree_root, repo_common_dir)` usando `git rev-parse --show-toplevel --git-common-dir` (1 spawn solo al abrir un proyecto o reubicarlo).
2. **Reconciliación tras `drain_repo_loads`:**
   - Si cambió `(worktree_root, branch_key)`, se cancela `ReadSlot::ReviewVerify` y se carga la sesión activa desde SQLite (en background).
   - En memoria (O(N), microsegundos):
     - Archivos que ya no aparecen en `working_files` → se podan de la sesión (si estaban presentes).
     - Archivos `Reviewed`/`Outdated` staged-only (`worktree_status == ' '`) → se comparan directamente con `<hI>` y `<hH>` en el acto.
     - Archivos `Reviewed`/`Outdated` unstaged/untracked → se encola un único worker en `ReadSlot::ReviewVerify` (acotado por `TaskCoordinator::read_gate()` y `CancelToken`) para verificar su huella vía Tier 1 (`git hash-object --no-filters`).
3. **Acción del usuario — "Marcar como revisado" / "Desmarcar":**
   - Si es staged-only (`worktree_status == ' '`): la huella exacta ya está en memoria → transición inmediata + persistencia asíncrona debounced (`150 ms`).
   - Si es unstaged/untracked: se lanza hashing de un solo archivo en segundo plano (sin bloquear el hilo UI); al completar, si `project_id`, `branch_key` y `request_id` coinciden, se guarda la entrada con su Blob OID real y se programa persistencia debounced.
   - Si se marca como `Pending` (desmarcar) o se confirma **"Restablecer revisión"**: se elimina la entrada o se limpia la sesión en memoria y se persiste de forma asíncrona.
4. **Cierre / cambio de proyecto:**
   - En `select_project` / `clear_active_project`: se cancela `ReadSlot::ReviewVerify` y se envía cualquier escritura pendiente de la sesión anterior antes de cambiar.
   - En `on_exit`: se realiza un *flush* final síncrono de los cambios pendientes (solo si la bandera `dirty` está activa).

---

## 8. Modelo de dominio `[Implementado en Etapa 4.1.1 — src/features/review/model.rs]`

Tipos mínimos, independientes de `egui`, `rusqlite` y `src/git/`:

```rust
pub(crate) const REVIEW_SCHEMA_VERSION: u32 = 1;

pub(crate) enum ReviewScope {
    WorkingTree,
}

pub(crate) enum BranchRef {
    Branch(String),
    Detached { head_oid: String },
    Unborn(String),
}

pub(crate) struct ReviewContextKey {
    repo_instance_id: String,
    worktree_root: String,
    branch_key: String, // "branch:<nombre>", "detached:<oid>" o "unborn:<nombre>"
}

pub(crate) struct ReviewContext {
    key: ReviewContextKey,
    repo_common_dir: String,
    object_format: GitObjectFormat,
    branch: BranchRef,
    head_oid: Option<String>,
    scope: ReviewScope,
}

pub(crate) enum WorktreeContentIdentity {
    Absent,
    GitIndexOid(String),
    RawBlobOid(String),
    SymlinkTargetOid(String),
    SubmoduleCommitOid(String),
    Unverifiable,
}

pub(crate) struct ContentFingerprint {
    pub(crate) head_blob_oid: Option<String>,
    pub(crate) index_blob_oid: Option<String>,
    pub(crate) worktree_content: WorktreeContentIdentity,
    pub(crate) head_mode: Option<u32>,
    pub(crate) index_mode: Option<u32>,
    pub(crate) worktree_mode: Option<u32>,
    pub(crate) change_kind: ReviewChangeKind,
    pub(crate) original_path: Option<String>,
    pub(crate) target_scope: ReviewTargetScope,
}

pub(crate) enum ReviewFileStatus {
    Pending,
    Reviewed,
    Outdated,
}

pub(crate) struct ReviewedFileEntry {
    pub(crate) file_path: String,
    pub(crate) fingerprint: ContentFingerprint,
    pub(crate) reviewed_at: i64,
    pub(crate) last_verified_at: i64,
}

pub(crate) struct ReviewSession {
    schema_version: u32,
    context: ReviewContext,
    session_epoch: u64,
    entries: HashMap<String, ReviewedFileEntry>,
    updated_at: i64,
}
```

### 8.1 Regla exacta de equivalencia (`ContentFingerprint::matches_reviewed`)

Un archivo revisado conserva `Reviewed` **únicamente** si:

1. Tanto la huella revisada como la actual son certificables (`!matches!(change_kind, Conflicted | Unverifiable)`).
2. `target_scope` coincide exactamente (`CombinedWorkingTree`, `StagedOnly` o `UnstagedOnly`).
3. `original_path` coincide exactamente (evita falsos `Reviewed` tras renombramientos/copias).
4. `head_blob_oid` y `head_mode` coinciden exactamente.
5. **Caso split (`MM` / `AM` / `RM` / `git add -p`):** si `index_blob_oid`/`index_mode` difiere entre `reviewed` y `current`, **o** alguno de los dos tiene cambios split (`head != index && index != worktree`), el resultado es **`Outdated`** salvo que coincidan **todos** los campos (`head_*`, `index_*`, `worktree_*` y `change_kind`).
6. **Transición limpia `stage`/`unstage`:** solo se conserva `Reviewed` cuando ambos estados son *unsplit*, `target_scope == CombinedWorkingTree`, `worktree_content` (misma variante tipada — nunca `GitIndexOid` vs. `RawBlobOid`) y `worktree_mode` coinciden exactamente, y los `change_kind` pertenecen a un par compatible (`Modified ↔ Modified`, `Deleted ↔ Deleted`, `Untracked ↔ Added`).
7. Ante cualquier otra discrepancia o incertidumbre → **`Outdated`**.

### 8.2 Consistencia entre visualización y revisión

- Cada carga/render de diff asocia un **`viewed_fingerprint`** a `(project_id, context_key, diff_generation, session_epoch)`.
- `ReviewSession::mark_reviewed(file_path, viewed_fingerprint, verified_fingerprint, expected_epoch, now)` exige:
  1. `expected_epoch == self.session_epoch` (rechaza tareas asíncronas previas a un `reset()` con `StaleEpoch`).
  2. `viewed_fingerprint.is_certifiable() && verified_fingerprint.is_certifiable()`.
  3. `viewed_fingerprint.matches_reviewed(&verified_fingerprint)` (si un agente externo modificó el archivo **después** de cargar el diff pero **antes** de pulsar *Marcar revisado*, falla con `ViewedSnapshotMismatch` y fuerza refresh en lugar de marcar código no visto).
- **Escenarios cubiertos explícitamente:**
  - **Diffs parciales (`TooLarge` / no cargados):** solo se permite marcar con advertencia o tras verificar `CombinedWorkingTree`; si la vista no cargó el contenido, no asociar `viewed_fingerprint` parcial engañoso.
  - **Filtros activos que ocultan diferencias (`StageFilter`, `-w`, búsqueda):** `target_scope` refleja explícitamente qué alcance vio el usuario (`StagedOnly`, `UnstagedOnly` o `CombinedWorkingTree`); `-w` no altera la huella real.
  - **Tarjetas staged y unstaged separadas:** si un archivo `MM` se revisa con `StagedOnly` o `UnstagedOnly`, cualquier cambio en el alcance correspondiente (incluido el índice sin cambiar `HEAD` ni worktree) invalida a `Outdated`.
  - **Cambio del archivo durante el cálculo de huella:** en 4.1.2, el worker revalida `stat` antes y después de `git hash-object` (si difiere, descarta el resultado y solicita refresh).
  - **Cambio de repositorio durante verificación:** `TaskCoordinator` cancela `ReadSlot::ReviewVerify` y descarta resultados con `project_id`/`context_key` distinto.
  - **Restablecimiento mientras hay tareas pendientes:** `reset()` incrementa `session_epoch`; toda tarea pendiente queda invalidada (`StaleEpoch`).
  - **Regla de oro:** nunca mostrar `Reviewed` de forma optimista antes de completar una validación satisfactoria.

### 8.3 Propiedad, ciclo de vida e invariantes

- Los tres estados (`Pending`, `Reviewed`, `Outdated`) son suficientes; `Pending` no se persiste (se infiere por ausencia en `entries`).
- `reconcile_working_tree` poda archivos ausentes de `working_files`, actualiza `head_oid` (commit parcial) y recalcula `ReviewProgress` preservando el invariante `total == reviewed + outdated + pending`.
- `next_pending_path` visita tanto `Pending` como `Outdated`, omitiendo `Reviewed`, con envolvente circular (*wrap-around*).

---

## 9. Estrategia de identificación e invalidación

**Política de contexto:** Se mantiene **una única sesión activa por `(worktree_root, branch_key)`**, permitiendo conservar el progreso al cambiar temporalmente de rama o trabajar en distintos worktrees del mismo repositorio sin mezclar estados.

| Escenario | Comportamiento de identidad | ¿Conserva o invalida? | Estado resultante |
|---|---|---|---|
| **Cambio de repositorio** (`select_project`) | Cambia `worktree_root`. | Cancela `ReadSlot::ReviewVerify`, guarda cambios pendientes y carga la sesión del nuevo proyecto. | Restaurado desde SQLite (o vacío si no existe). |
| **Cambio de rama** (`switch_branch` / externo) | Cambia `branch_key` (`branch:a` → `branch:b`). | Conserva la sesión de `a` en SQLite; carga la sesión de `b`. | Independiente por rama. |
| **Commit parcial en misma rama** (`HEAD` cambia) | `branch_key` se mantiene; `head_oid` se actualiza solo para ramas nombradas. | Los archivos ya commiteados salen de `working_files` y se podan. Los archivos no incluidos cuyo `ContentFingerprint` no cambió se **conservan**. | `Reviewed` para intactos; podados los commiteados. |
| **Commit `--amend` / `reset` / `pull`** | `head_oid` cambia. | Cada archivo revisado se compara por su `ContentFingerprint`: si cambió la base (`<hH>`) o el contenido, pasa a `Outdated`. | Seguro — nunca falso `Reviewed`. |
| **Rebase en progreso o completado** | `branch_key` puede pasar a `detached:<oid>` durante rebase y volver a `branch:<nombre>` al finalizar. | En conflictos o cambios de `<hH>`/`<hI>`, cada entrada afectada pasa a `Outdated`; `Conflicted` nunca hereda `Reviewed`. | Seguro — invalida lo afectado. |
| **Detached HEAD** | `branch_key = "detached:<head_oid>"`. | Si se mueve a otro commit en detached HEAD, cambia `branch_key` (nueva sesión). En el mismo commit, se conserva. | Aislado por commit base. |
| **Archivo renombrado (`R` o `RM`)** | Aparece con nueva `file_path` y `old_path`. | No se traslada ciegamente `Reviewed` si cambia el contenido o la ruta (`old_path` se poda; `new_path` inicia `Pending` salvo que el usuario lo marque). En MVP es más simple y evita falsos `Reviewed`. | `Pending` (conservador). |
| **Archivo eliminado (`D` tracked)** | `file_path` permanece en `working_files` con `change_kind = Deleted`, `worktree_content = Absent`. | Puede marcarse como `Reviewed` (revisaste el borrado). Si el archivo reaparece o cambia `<hH>`, pasa a `Outdated`. | `Reviewed` / `Outdated` según huella. |
| **Archivo revertido/descartado** | Desaparece de `working_files`. | Se poda de `entries` en la reconciliación. Si vuelve a editarse más tarde, iniciará `Pending`. | Podado → `Pending` si regresa. |
| **Archivo nuevo (`??` untracked / `A` staged)** | `head_blob_oid = None`, `worktree_content = RawBlobOid(oid)`. | Puede revisarse en `??`; al hacer `git add`, si es unsplit y coincide el `RawBlobOid`/modo → **conserva `Reviewed`**. | `Reviewed` mientras coincida identidad y alcance. |
| **Cambio de índice sin cambiar `HEAD` ni worktree (`git add -p`, `MM`)** | `index_blob_oid` o `index_mode` cambia respecto al snapshot revisado. | **Siempre invalida** (`Outdated`) hasta volver a revisar el nuevo estado efectivo. | **`Outdated`**. |
| **Mover entre staged ↔ unstaged** | `<hH>`, modo y contenido efectivo idénticos (`blob_oid(worktree) == hI`) y sin split (`MM`). | **Conserva `Reviewed`** únicamente cuando se demuestra identidad de contenido y alcance (`CombinedWorkingTree`). | `Reviewed` (o `Outdated` seguro). |
| **Agente IA modifica archivo revisado** | Cambia el Blob OID en disco (incluso con mismo tamaño o mismo segundo). | Al refresh por foco/manual, `ReadSlot::ReviewVerify` recalcula el hash (o guardia `<2s` fuerza recálculo). | **`Outdated`**. |
| **Unborn HEAD (repo sin commits)** | `branch_key = "unborn:<nombre>"`, `head_oid = None`. | Funciona igual que con archivos nuevos (`head_blob_oid = None`). | Totalmente soportado. |
| **Múltiples worktrees del mismo repo** | `worktree_root` distinto, mismo `repo_common_dir`. | Sesiones **separadas** por `worktree_root`. | Sin colisiones entre worktrees. |
| **Cambio de `-w` (`ignore_whitespace`)** | No altera bytes del archivo ni OIDs. | **No invalida** la revisión. | Conservado. |

---

## 10. Estrategia de persistencia `[Implementado en Etapa 4.1.3]`

Reutilización de `git_diff_ui.sqlite` (`src/persistence/mod.rs`) mediante `src/persistence/reviews.rs` (0 dependencias nuevas, WAL + `PRAGMA foreign_keys = ON` verificado en cada conexión).

### 10.1 Esquema SQL definitivo (v1)

Se registra la clave `review_schema_version = "1"` en `settings` (`INSERT OR IGNORE`) y se crean de forma idempotente dos tablas independientes sin alterar `settings`, `projects` ni `git_shortcuts`:

```sql
CREATE TABLE IF NOT EXISTS review_sessions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    repo_instance_id TEXT NOT NULL,
    worktree_root TEXT NOT NULL,
    repo_common_dir TEXT NOT NULL,
    branch_key TEXT NOT NULL,
    head_oid TEXT,
    object_format TEXT NOT NULL,
    scope TEXT NOT NULL DEFAULT 'working_tree',
    schema_version INTEGER NOT NULL DEFAULT 1,
    session_epoch INTEGER NOT NULL DEFAULT 1,
    mutation_version INTEGER NOT NULL DEFAULT 1,
    updated_at INTEGER NOT NULL,
    UNIQUE(repo_instance_id, worktree_root, branch_key)
);

CREATE TABLE IF NOT EXISTS review_files (
    session_id INTEGER NOT NULL,
    file_path TEXT NOT NULL,
    head_blob_oid TEXT,
    index_blob_oid TEXT,
    worktree_content_kind TEXT NOT NULL,
    worktree_content_oid TEXT,
    head_mode INTEGER,
    index_mode INTEGER,
    worktree_mode INTEGER,
    change_kind TEXT NOT NULL,
    original_path TEXT,
    target_scope TEXT NOT NULL,
    reviewed_at INTEGER NOT NULL,
    last_verified_at INTEGER NOT NULL,
    PRIMARY KEY(session_id, file_path),
    FOREIGN KEY(session_id) REFERENCES review_sessions(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_review_sessions_updated_at
    ON review_sessions(updated_at);
```

**No** se almacenan metadatos de `stat` (`len`, `mtime`), código fuente ni diffs completos.

### 10.2 Correspondencia dominio ↔ SQLite, concurrencia, límites y seguridad

- **`[Hecho comprobado]`** `src/persistence/mod.rs` (`configure_connection`) ahora activa y verifica explícitamente `PRAGMA foreign_keys = ON` (debe retornar `1`), además de `PRAGMA journal_mode = WAL`, `PRAGMA synchronous = NORMAL` y `PRAGMA busy_timeout = 5000` en `Database::open_at_path` y `ReviewStore::open_path`. `Database::open_in_memory` también activa y verifica `PRAGMA foreign_keys = ON`.

| Campo SQL | Campo/tipo de dominio | Validación / regla |
|---|---|---|
| `review_sessions.repo_instance_id` | `ReviewContextKey::repo_instance_id` | No vacío; parte de `UNIQUE(repo_instance_id, worktree_root, branch_key)` |
| `review_sessions.worktree_root` | `ReviewContextKey::worktree_root` | No vacío; ruta normalizada |
| `review_sessions.repo_common_dir` | `ReviewContext::repo_common_dir` | No vacío |
| `review_sessions.branch_key` | `BranchRef` (`branch:<n>`, `detached:<oid>`, `unborn:<n>`) | Parseado con `BranchRef::from_branch_key` |
| `review_sessions.head_oid` | `ReviewContext::head_oid` | Validado por `object_format.is_valid_oid` e invariantes `Unborn`/`Detached` |
| `review_sessions.object_format` | `GitObjectFormat` (`sha1`, `sha256`) | Rechaza valores desconocidos |
| `review_sessions.scope` | `ReviewScope` (`working_tree`) | Rechaza valores desconocidos |
| `review_sessions.schema_version` | `REVIEW_SCHEMA_VERSION` (`1`) | Versión incompatible devuelve `IncompatibleSchemaVersion` |
| `review_sessions.session_epoch` | `ReviewSession::session_epoch` (`>= 1`) | Se incrementa en cada `reset_review_session` |
| `review_sessions.mutation_version` | Control optimista de escritura (`>= 1`) | Se valida y se incrementa en cada transacción `BEGIN IMMEDIATE` |
| `review_files.worktree_content_kind` / `oid` | `WorktreeContentIdentity` (6 variantes explícitas) | `absent` y `unverifiable` exigen `oid IS NULL`; las otras 4 exigen OID válido según `object_format`; `unverifiable` no se certifica ni se carga como revisado |
| `review_files.{head,index,worktree}_mode` | `Option<u32>` | Validado con `u32::try_from` |
| `review_files.change_kind` | `ReviewChangeKind` (9 variantes) | Rechaza valores desconocidos; `conflicted`/`unverifiable` no certificables |
| `review_files.original_path` | `Option<String>` | Validado con `is_valid_review_rel_path` cuando `Some` |
| `review_files.target_scope` | `ReviewTargetScope` | `combined_working_tree`, `staged_only`, `unstaged_only` |
| `review_files.reviewed_at`, `last_verified_at` | `i64` | `load_review_session` es de solo lectura: **nunca** actualiza `last_verified_at` |

| Requisito | Estrategia implementada / planificada para 4.1.4 |
|---|---|
| **Fuera de los repositorios** | Vive en `app_data_dir()/git_diff_ui.sqlite`. Nunca escribe dentro de repos Git ni de `.git/`. |
| **Versionamiento del esquema** | `review_schema_version = "1"` en `settings`. Si existe una versión incompatible o tablas sin marcador de versión, `init_review_schema` **no sobrescribe ni altera** datos y las operaciones de revisión devuelven `IncompatibleSchemaVersion`, mientras `settings`/`projects`/`git_shortcuts` siguen operando. |
| **Concurrencia optimista entre instancias** | Todas las mutaciones (`upsert`, `delete`, `reset`, `update_metadata`, `delete_session`) corren dentro de `ImmediateTx` (`BEGIN IMMEDIATE ... COMMIT` con `ROLLBACK` en `Drop`) validando `(session_id, session_epoch, mutation_version)` e incrementando `mutation_version` atómicamente. Conflictos devuelven `StaleSessionVersion` o `SessionNotFound` sin clobbering ni resurrección. |
| **Recuperación ante datos corruptos** | Filas con enum/OID/ruta/modo inválidos se rechazan con `InvalidStoredData` sin aceptar revisiones falsas. Errores físicos de SQLite se reportan vía `ReviewPersistenceError::Sqlite` (sin prometer aislamiento frente a corrupción física global del archivo DB). |
| **Límites y protección de sesión activa** | `MAX_REVIEW_SESSIONS = 64`, `MAX_REVIEW_FILES = 10_000`, `INACTIVE_SESSION_TTL_SECS = 30 días`, `OTHER_INSTANCE_ACTIVE_GRACE_SECS = 1 h`. La poda (`prune_review_storage`) **nunca** borra `active_session_id` ni sesiones dentro de la ventana de gracia al aplicar topes de cantidad. Si la sesión activa alcanza el límite global, se conservan los datos y se devuelve `StorageLimitReached`. |
| **Preparación asíncrona (4.1.4)** | `ReviewStore` (`Send`, conexión WAL dedicada por `open_path`) está listo para vivir en un hilo escritor dedicado en 4.1.4 con cola FIFO, debounce de `150 ms`, cancelación y flush de cierre acotado a `500 ms`. En 4.1.3 aún no se crean hilos permanentes ni se conecta con `egui`/`GitDiffApp`. |
| **Solo metadatos** | Únicamente rutas POSIX relativas, OIDs, modos, tipo, alcance y timestamps. **Cero código fuente ni diffs.** |

### 10.3 Resolución de discrepancias previas (Etapa 4.1.3)

Todas las discrepancias detectadas entre el borrador de Etapa 4.0 y el modelo 4.1.1/4.1.2 quedaron **resueltas** en `src/persistence/reviews.rs`:

| Campo del modelo actual (`model.rs` / `fingerprint.rs`) | Estado en esquema v1 definitivo |
|---|---|
| `ReviewContextKey::repo_instance_id` | **Resuelto:** `repo_instance_id TEXT NOT NULL` incluido en `UNIQUE(repo_instance_id, worktree_root, branch_key)`. |
| `ReviewContext::object_format` (`Sha1`/`Sha256`) | **Resuelto:** `object_format TEXT NOT NULL` validado al guardar y cargar. |
| `ReviewSession::session_epoch` + concurrencia | **Resuelto:** `session_epoch INTEGER NOT NULL` y `mutation_version INTEGER NOT NULL` verificados en `BEGIN IMMEDIATE`. |
| `ContentFingerprint::index_blob_oid` | **Resuelto:** `index_blob_oid TEXT` persistido y validado. |
| `ContentFingerprint::worktree_content` (`WorktreeContentIdentity`) | **Resuelto:** `worktree_content_kind TEXT NOT NULL` + `worktree_content_oid TEXT` preservando las 6 variantes explícitas. |
| `head_mode`, `index_mode`, `worktree_mode`, `change_kind` | **Resuelto:** columnas independientes `INTEGER` (`u32`) y `change_kind TEXT NOT NULL`. |
| `original_path`, `target_scope` | **Resuelto:** persistidos y validados. |
| `ReviewedFileEntry::last_verified_at` | **Resuelto:** persistido y no mutado al restaurar. |
| Antiguos `stat_len`, `stat_mtime_secs`, `stat_mtime_nanos`, `file_kind` | **Eliminados** del esquema SQLite (no forman parte de la identidad efectiva del contenido). |

---

## 11. Propuesta de integración con la interfaz existente `[Propuesta arquitectónica]`

### 11.1 Restricciones cumplidas

- No se rediseña ninguna vista ni se añade una pantalla o dashboard nuevo.
- No se crean colores nuevos ni se modifican `themes/*.json` o `src/theme.rs`.
- Total compatibilidad con modos **Light**, **Dark** y temas JSON personalizados.
- Reutilización íntegra de `ui::badge`, `ui::Button`, `ui::segmented`, `ui::dialog` y `icons`.

### 11.2 Ubicación conceptual en la vista `Changes`

```text
+---------------------------------------------------------------------------------+
| [Topbar existente sin cambios]                                                  |
+---------------------------------------------------------------------------------+
| [Todos (12) | Pendientes | Preparados]  [Filtrar archivo...]  [Buscar]          |
| [Expandir]  [Split | Unif.]  [Opciones]   [Revisión: Todos | Pend. | Desact. | Rev.] |
+---------------------------------------------------------------------------------+
| Archivos modificados (12)   [Revisados 4/12 · 1 desactualizado]                 |
|                                         [Siguiente pendiente] [Restablecer]     |
+---------------------------------------------------------------------------------+
| [v] src/app/runtime.rs        +14 -2  [Modificado]  [✓ Revisado]  [Desmarcar]   |
|     ... diff existente ...                                                      |
| [v] src/features/foo.rs       +8  -1  [Modificado]  [⚠ Desact.]   [Revisar]     |
|     ... diff existente ...                                                      |
| [v] src/features/bar.rs       +3  -0  [Agregado]                  [Revisar]     |
+---------------------------------------------------------------------------------+
```

| Elemento | Punto de integración real | Componente y tokens existentes |
|---|---|---|
| **Badge `Revisado`** | `FileHeader::controls` (`src/features/changes/diff_view.rs:344-404`) | `ui::badge` con `icons::CHECK`, `pal.conflict_resolved_bg` y `pal.conflict_resolved_fg`. |
| **Badge `Desactualizado`** | `FileHeader::controls` (`src/features/changes/diff_view.rs:344-404`) | `ui::badge` con `icons::WARNING`, `pal.warn_box_bg` y `pal.warn_box_fg`. |
| **Indicador `Pendiente`** | Omitir badge para mantener limpieza visual; solo mostrar acción `Revisar`. | Sin ruido adicional en el header. |
| **Acción marcar/desmarcar** | `FileHeader::render_action` + `DiffCardAction::ToggleReviewed` (`diff_view.rs:23-34`) | `ui::Button::new(..., Variant::Ghost).compact()` (icono `icons::CHECK` en modo `compact`). |
| **Progreso (`X/Y`)** | Encabezado de `render_working_tab` (`src/features/changes/view.rs:345-367`) | `RichText` compacto con `pal.text_muted` (y `pal.warn_box_fg` solo si `outdated > 0`). |
| **Siguiente pendiente** | Encabezado de `render_working_tab` (`view.rs:369+`) | `ui::Button::new(..., Variant::Secondary).compact()` → fija `pending_scroll_to_file` y expande la tarjeta si estaba colapsada. |
| **Restablecer revisión** | Encabezado de `render_working_tab` (`view.rs:369+`) | `ui::Button::new(..., Variant::Ghost).compact()` → abre `ui::dialog` de confirmación (mismo patrón que `render_discard_confirm_modal`). |
| **Filtro por estado de revisión** | `render_diff_toolbar` (`src/features/changes/view.rs:35-315`) | `ui::segmented` compacto (`Todos`, `Pendientes`, `Desactualizados`, `Revisados`) dentro de `horizontal_wrapped`, integrado en `FilteredIndicesCacheKey` (`changes/mod.rs:80`). |
| **Indicador en `Ver todos`** | `render_files_modal` (`src/features/changes/view.rs:903-1003`) | Glifo compacto (`icons::CHECK` / `icons::WARNING`) junto al estado Git de cada fila. |

---

## 12. Diagramas Mermaid

### 12.1 Diagrama conceptual de estados de un archivo en revisión

```mermaid
stateDiagram-v2
    [*] --> Pending : Archivo aparece en working_files
    Pending --> Reviewed : Usuario marca revisado (guarda ContentFingerprint)
    Reviewed --> Outdated : Cambia blob OID en worktree, indice o HEAD
    Reviewed --> Outdated : Archivo entra en conflicto o supera tope de hash
    Outdated --> Reviewed : Usuario vuelve a marcar revisado (actualiza fingerprint)
    Reviewed --> Pending : Usuario desmarca o restablece revision
    Outdated --> Pending : Usuario desmarca o restablece revision
    Reviewed --> [*] : Archivo sale de working_files (commit/revert/discard)
    Outdated --> [*] : Archivo sale de working_files
    Pending --> [*] : Archivo sale de working_files
    note right of Reviewed
        Stage o unstage con el mismo contenido
        mantiene el mismo Blob OID y conserva Reviewed.
    end note
```

### 12.2 Integración arquitectónica propuesta

```mermaid
flowchart LR
    subgraph UI["Capa UI (egui)"]
        Toolbar["changes/view.rs (toolbar + progreso + next)"]
        Card["changes/diff_view.rs (FileHeader badge/toggle)"]
        FilesModal["changes/view.rs (Ver todos)"]
    end

    subgraph App["Coordinación (GitDiffApp)"]
        Runtime["app/runtime.rs (update + on_exit)"]
        ReviewAct["features/review/actions.rs"]
        ChangesAct["features/changes/actions.rs"]
    end

    subgraph Pure["Dominio puro (sin egui)"]
        Model["features/review/model.rs"]
        FP["features/review/fingerprint.rs (Tier 0/1 --no-filters)"]
    end

    subgraph Infra["Infraestructura existente"]
        Jobs["jobs/mod.rs (ReadSlot::ReviewVerify + CancelToken)"]
        Git["git/ (status porcelain=v2 metadata)"]
        DB["persistence/reviews.rs (SQLite WAL async)"]
    end

    Toolbar --> ReviewAct
    Card --> ReviewAct
    FilesModal --> Model
    Runtime --> ReviewAct
    ChangesAct --> ReviewAct
    ReviewAct --> Model
    ReviewAct --> Jobs
    Jobs --> FP
    ChangesAct --> Git
    Git --> ReviewAct
    ReviewAct --> DB
```

---

## 13. Línea base y presupuesto de rendimiento

### 13.1 Mediciones actuales en commit `7ed6884` `[Medición realizada]`

- **Binario `release`** (`opt-level = "s"`, `lto = "thin"`, `strip = true`, `codegen-units = 1`): **`8,297,488` bytes (7.9 MiB)**.
- **Suite histórica `perf_baseline_suite`** (`release`, mediana de 5 corridas):
  - `full_repo_load_median_ms`: **117.25 ms**
  - `fast_repo_switch_median_ms`: **47.93 ms**
  - `working_diff_parse_median_ms`: **46.78 ms**
  - `search_in_diffs_median_ms`: **0.02 ms**
  - `search_in_repo_median_ms`: **17.89 ms**
- **Suite `stage3_benchmark_suite`** (`release`):
  - Arranque (componentes aislados): `db_open = 0.03 ms`, `settings = 0.00 ms`, `git_check = 12.11 ms`, `themes = 0.40 ms` (`8` temas).
  - Sintaxis: `10k` líneas Rust = **6.79 ms**; `200 KB` minificado = **1.47 ms**.

| Escenario | `open_total_ms` | `lazy_open_ms` (spawns) | `first_batch8_ms` | `diff_heap_kb` | `stream_diff_search_ms` | `graph_load_ms` (spawns) | `catalog_ms` (spawns) |
|---|---:|---:|---:|---:|---:|---:|---:|
| `small` | 46.96 ms | **46.21 ms** (5) | 15.92 ms | 6 KB | 35.45 ms | 32.78 ms (2) | 22.33 ms (3) |
| `medium` | 88.16 ms | **80.33 ms** (5) | 15.37 ms | 165 KB | 88.13 ms | 62.08 ms (2) | 23.94 ms (3) |
| `large` | 231.20 ms | **202.59 ms** (5) | 18.15 ms | 670 KB | 202.58 ms | 181.17 ms (2) | 23.64 ms (3) |
| `extreme` | 79.85 ms | **65.25 ms** (5) | 23.01 ms | 2,226 KB | 73.62 ms | 32.46 ms (2) | 23.94 ms (3) |

- **Runner de benchmark (`/usr/bin/time -l`):** `maximum resident set size = 97,550,336 B (93.0 MiB)`, `peak memory footprint = 73,040,472 B (69.7 MiB)`.
  - **Importante:** este valor corresponde **exclusivamente al proceso de prueba `stage3_benchmark_suite`** (que además genera fixtures de hasta 25,000 archivos y 50,000 commits con `git fast-import`). **No representa** el consumo RSS ni la CPU en reposo de la aplicación GUI `GitViewerRust`.

### 13.2 Evaluación del presupuesto propuesto para Etapa 4.1

| Métrica | Límite propuesto | ¿Realista? | Impacto esperado `[Suposición]` | Cómo verificar |
|---|---:|---|---|---|
| Regresión tiempo de arranque | ≤ 5% | **Sí** | ~0 ms (tablas ligeras, carga de sesión diferida tras abrir proyecto). | `startup_db_open_ms` en `stage3_benchmark_suite` + cronometraje GUI. |
| RAM adicional sin revisión activa | ≤ 3 MB | **Sí** | `< 10 KB` (structs vacíos en `ReviewState`). | Tamaño en bytes + medición GUI en escritorio. |
| RAM adicional con 1,000 archivos en revisión | ≤ 10 MB | **Sí** | `~0.25–0.5 MB` (1,000 entradas + `RepoIdentityCache` acotada a 64). | Benchmark dedicado en `perf_baseline.rs` (Etapa 4.1.6). |
| Incremento tamaño del ejecutable `release` | ≤ 5% (≤ ~415 KB) | **Sí** | `+30–80 KB` (sin nuevas dependencias). | `stat -f "%z" target/release/GitViewerRust` antes vs. después. |
| Nuevas dependencias | 0 | **Sí** | **0** (`Cargo.toml` y `Cargo.lock` intactos). | Diff de `Cargo.toml`/`Cargo.lock`. |
| Operaciones bloqueantes en hilo principal | 0 | **Sí** | **0** (hashing y writes SQLite en workers). | Auditoría de código + pruebas de cancelación. |
| Modificaciones involuntarias al repositorio | 0 | **Sí** | **0** (solo lectura de working tree + SQLite externo). | Test de integración verificando hashes/status/mtimes de `.git/`. |
| Regresiones en pruebas existentes | 0 | **Sí** | 127/127 tests existentes en verde. | `cargo test --offline --locked`. |

**Limitación de medición en este entorno:** el sandbox actual es headless (sin sesión gráfica ni acceso libre a `ps` dentro del runner: `rss_kb=0` en la salida interna). Para medir la aplicación GUI real después de Etapa 4.1:
- **macOS:** `./target/release/GitViewerRust` → `ps -o rss,pcpu,thcount -p <PID>` / Instruments.
- **Linux:** `/usr/bin/time -v ./target/release/GitViewerRust` o `pidstat -r -u -p <PID> 1`.
- **Windows:** `Get-Process GitViewerRust | Select-Object WorkingSet64,CPU,Threads`.

### 13.3 Resultados reales de Etapa 4.1.2 (`stage4_fingerprint_benchmark_suite`, `release`) `[Medición realizada]`

- **Binario `release`:** **`8,297,520` bytes** (baseline `7ed6884`: `8,297,488` bytes; **Δ `+32` bytes**, `review` bajo `#[cfg(test)]` hasta 4.1.4).
- **`PERF_BASELINE` (sin regresión):** `full_repo_load_median_ms = 109.36 ms`, `fast_repo_switch_median_ms = 47.62 ms`, `working_diff_parse_median_ms = 45.40 ms`, `search_in_diffs_median_ms = 0.02 ms`, `search_in_repo_median_ms = 15.18 ms`.

| Escenario `BENCH_S4` | Archivos | Tiempo | Spawns Git | Max conc. | Nota |
|---|---:|---:|---:|---:|---|
| `working_summary` | 1,010 | — | **3** | — | **0 spawns extra** respecto a Etapa 3.1 |
| `oversize_pre_check` | 10 | — | **0** | — | Rechazo pre-hash sin invocar Git |
| `staged_tier0` | 1 / 10 / 100 | **0.03 / 0.04 / 0.07 ms** | **0** | 0 | Reutiliza `<hI>` de `porcelain=v2` |
| `unstaged_raw` | 1 / 10 / 100 | **12.70 / 12.25 / 50.40 ms** | 1 / 1 / 2 | 1 | Lotes `--no-filters --stdin-paths` |
| `untracked_raw` | 1 / 10 / 100 | **12.37 / 12.33 / 75.05 ms** | 1 / 1 / 2 | 1 | Lotes `--no-filters --stdin-paths` |
| `large_10x2mb` (20 MB) | 10 | **60.27 ms** | **1** | 1 | 20 MB en 1 sola invocación |
| `mixed_1000_tier0` | 1,000 | **291.59 ms** | **8** | 1 | 500 staged + 350 unstaged + 150 untracked |
| `mixed_1000_raw` | 1,000 | **577.08 ms** | **16** | 1 | Verificación raw de los 1,000 archivos |
| `cancel_immediate` | 1,000 | **0.000 ms** | **0** | 0 | Cancelación cooperativa inmediata |

**Estado de pruebas locales tras 4.1.2 (macOS `aarch64-apple-darwin`):** **144 passed, 0 failed, 3 ignored**.

### 13.4 Resultados reales de Etapa 4.1.3 (`stage4_persistence_benchmark_suite`, `release`) `[Medición realizada]`

- **Binario `release`:** **`8,314,064` bytes** (`+16,544 B` / `+0.20%` vs 4.1.2 `8,297,520 B`; `+16,576 B` / `+0.20%` vs línea base 4.0 `8,297,488 B`).
  - **Alcance del código en producción vs `#[cfg(test)]`:** en producción solo se incluyen `configure_connection` (`PRAGMA foreign_keys = ON` + verificación), `Database::open_at_path` y `reviews::init_review_schema`. Las operaciones CRUD tipadas con `model.rs` (`ReviewStore` / `store`) permanecen bajo `#[cfg(test)]` alineadas con `features::review` hasta Etapa 4.1.4.
- **`PERF_BASELINE` (sin regresión):** `full_repo_load_median_ms = 112.77 ms`, `fast_repo_switch_median_ms = 48.63 ms`, `working_diff_parse_median_ms = 46.25 ms`, `search_in_diffs_median_ms = 0.02 ms`, `search_in_repo_median_ms = 15.11 ms`.

| Operación `BENCH_S4_DB` (SQLite WAL real en disco) | Cantidad | Tiempo / tamaño |
|---|---:|---:|
| `schema_create` (`open_at_path` DB nueva) | — | **2.247 ms** |
| `single_upsert` (50 secuenciales) | 50 | mediana **0.077 ms** / media **0.079 ms** |
| `batch_save_load` (`n=1`) | 1 | save **0.077 ms** / load **0.055 ms** |
| `batch_save_load` (`n=100`) | 100 | save **0.318 ms** / load **0.126 ms** |
| `batch_save_load` (`n=1000`) | 1,000 | save **2.230 ms** / load **1.024 ms** |
| `db_size_1000_files` (antes de checkpoint) | 1,000 | DB **49,152 B** + WAL **1,281,352 B** |
| `db_size_1000_files` (tras `wal_checkpoint(TRUNCATE)`) | 1,000 | **356,352 B** (~348 KiB) |
| `reset_1000_files` | 1,000 | **0.773 ms** |
| `prune` (64 sesiones, 32 expiradas) | 64 | **0.134 ms** (`32` eliminadas, `32` conservadas) |

**Estado de pruebas locales tras 4.1.3 (macOS `aarch64-apple-darwin`):** **160 passed, 0 failed, 4 ignored** (`cargo clippy --offline --locked --all-targets -- -D warnings`: 0 issues).

---

## 14. Plan de pruebas `[Propuesta arquitectónica]`

Reutilizando `TempDirGuard` (`src/stage3_tests.rs:25`), `Database::open_in_memory()` (`src/persistence/mod.rs:48`) y `perf_baseline.rs`.

| # | Caso de prueba | Tipo | Módulo destino |
|---|---|---|---|
| 1 | Transiciones de estado (`Pending` ↔ `Reviewed`, `Reviewed` → `Outdated` → `Reviewed`, reset, poda) | Unitaria | `features/review/model.rs` |
| 2 | Detección de modificación posterior (incluye cambio de igual longitud y *racy edit* en mismo segundo `< 2s`) | Unitaria + Integración | `fingerprint.rs`, `src/stage4_tests.rs` |
| 3 | Vectores conocidos SHA-1 / SHA-256 de Git Blob OID (`git hash-object`) | Unitaria | `features/review/fingerprint.rs` |
| 4 | Cambio de rama conserva sesión independiente de cada rama | Integración | `src/stage4_tests.rs` |
| 5 | Cambio de `HEAD` (commit parcial mantiene intactos como `Reviewed`; `--amend`/`reset`/`rebase` invalidan los afectados) | Integración | `src/stage4_tests.rs` |
| 6 | Transición entre staged y unstaged (`git add`, `restore --staged`, staging parcial) | Integración | `src/stage4_tests.rs` |
| 7 | Archivos renombrados (`R` puro y `RM` modificado) no producen falso `Reviewed` | Integración | `src/stage4_tests.rs` |
| 8 | Archivos eliminados (`D` revisable, descarte/revert poda la entrada) | Integración | `src/stage4_tests.rs` |
| 9 | Archivos nuevos (`??` revisado que pasa a `A` conservando `Reviewed`) | Integración | `src/stage4_tests.rs` |
| 10 | Múltiples repositorios con rutas homónimas aislados | Integración | `src/stage4_tests.rs` |
| 11 | Múltiples worktrees enlazados (`git worktree add`) con sesiones separadas | Integración | `src/stage4_tests.rs` |
| 12 | Persistencia y restauración completa entre instancias de `Database` | Unitaria | `src/persistence/reviews.rs` |
| 13 | Recuperación ante corrupción / versión de esquema desconocida sin afectar `settings`/`projects` | Unitaria | `src/persistence/reviews.rs` |
| 14 | Modificación concurrente externa mientras corre verificación en background (descarta resultado obsoleto) | Integración | `src/stage4_tests.rs` |
| 15 | Archivos grandes (`> 16 MB` streaming correcto con buffer 64 KB; `> 256 MB` marcado `UnverifiableLarge`) | Unitaria | `fingerprint.rs` |
| 16 | Repositorio con **1,000+ archivos modificados** (memoria, tiempo de reconciliación y filtrado cacheado) | Rendimiento (`#[ignore]`) | `src/perf_baseline.rs` |
| 17 | Cancelación cooperativa vía `CancelToken` durante hashing y cambio de repositorio | Unitaria + Integración | `fingerprint.rs`, `src/stage4_tests.rs` |
| 18 | Portabilidad de normalización de rutas (Windows `\`, mayúsculas, Unicode, espacios, comillas) | Unitaria | `model.rs`, `reviews.rs` |
| 19 | **Ausencia total de modificaciones al repositorio** (`git status`, `HEAD`, índice y `.git/` intactos antes/después de marcar/resetear) | Integración | `src/stage4_tests.rs` |
| 20 | **Cambio en el índice sin cambiar `HEAD` ni worktree** (`git add -p`, split `MM`, cambio `index_blob_oid` / `index_mode`) → **`Outdated`** | Unitaria + Integración | `model.rs`, `src/stage4_tests.rs` |
| 21 | **Edición externa entre carga de diff y clic en *Marcar revisado*** → rechazo `ViewedSnapshotMismatch` | Unitaria + Integración | `model.rs`, `src/stage4_tests.rs` |
| 22 | **`PRAGMA foreign_keys = ON`** (borrado en cascada en `review_files`) y **protección de sesión activa durante poda** | Unitaria | `src/persistence/reviews.rs` |
| 23 | **Paridad de `git hash-object --stdin-paths`** con `.gitattributes`, `core.autocrlf`, symlinks y submódulos | Integración | `src/stage4_tests.rs` |
| 24 | **Orden estricto `Mark`/`Unmark`/`Reset`** + rechazo de escrituras/verificaciones obsoletas por `session_epoch` | Unitaria + Integración | `model.rs`, `reviews.rs`, `stage4_tests.rs` |

---

## 15. Archivos que se modificarían durante la implementación

### 15.1 Archivos nuevos estrictamente necesarios

| Archivo | Responsabilidad |
|---|---|
| `src/features/review/mod.rs` | `ReviewState`, mensajes mpsc, constantes y re-exportaciones `pub(crate)`. |
| `src/features/review/model.rs` | Estructuras de dominio puras, transiciones, evaluación y `ReviewProgress`. |
| `src/features/review/fingerprint.rs` | `RepoIdentity`, `RepoIdentityCache`, contratos de snapshot y fingerprinting Tier 0/1 con `git hash-object --no-filters` (sin `-w`). |
| `src/features/review/actions.rs` | Reconciliación con `RepoLoad`, marcado/desmarcado asíncrono, navegación y persistencia debounced. |
| `src/persistence/reviews.rs` | Esquema `review_sessions` / `review_files`, load, upsert por fila, delete/reset y poda LRU/TTL. |
| `src/stage4_tests.rs` | Suite de integración de sesiones de revisión (`#[cfg(test)]`). |

### 15.2 Archivos existentes con cambios mínimos y puntuales

| Archivo | Cambio previsto |
|---|---|
| `src/features/mod.rs` | Declarar `pub(crate) mod review;`. |
| `src/persistence/mod.rs` | Declarar `pub(crate) mod reviews;` e invocar creación de tablas en `init_schema()`. |
| `src/git/models.rs` | Añadir campos opcionales `head_oid`, `head_blob_oid`, `index_blob_oid`, `worktree_mode` en `WorkingSummary` / `WorkingFile`. |
| `src/git/parsers.rs` | Retener `# branch.oid`, `<mW>`, `<hH>`, `<hI>` en `parse_porcelain_v2_z`. |
| `src/git/status_diff.rs` | Propagar `head_oid` y helper ligero `resolve_repo_identity` (`worktree_root`, `repo_common_dir`). |
| `src/git/mod.rs` | Re-exportar `resolve_repo_identity`. |
| `src/jobs/mod.rs` | Añadir variante `ReadSlot::ReviewVerify`. |
| `src/app/mod.rs` | Añadir campo `review: ReviewState` en `GitDiffApp`. |
| `src/app/runtime.rs` | Drenar `drain_review_tasks(ctx)`, programar `next_wake` para debounce de persistencia, renderizar modal de reset y ejecutar flush en `on_exit`. |
| `src/features/workspace/actions.rs` | Limpiar/cancelar verificación de revisión en `clear_active_project` y `select_project`. |
| `src/features/changes/mod.rs` | Añadir `review_filter` y `review_generation` en `ChangesState`/`FilteredIndicesCacheKey`. |
| `src/features/changes/actions.rs` | Llamar reconciliación en `drain_repo_loads` y filtrar en `filtered_diff_indices`. |
| `src/features/changes/diff_view.rs` | Badge y acción `ToggleReviewed` en `FileHeader`. |
| `src/features/changes/view.rs` | Barra de progreso, `Siguiente pendiente`, `Restablecer`, filtro en toolbar e indicador en `render_files_modal`. |
| `src/perf_baseline.rs` | Escenario opcional de benchmark de revisión con 1,000 archivos. |

**Archivos que NO se modifican:** `Cargo.toml`, `Cargo.lock`, `.github/workflows/*`, `src/theme.rs`, `themes/*`, `src/ui/*` (solo reutilización).

---

## 16. Plan incremental de implementación (Etapa 4.1)

Cada fase deja el proyecto compilable, con **0 warnings de Clippy** y todos los tests en verde.

| Fase | Objetivo | Archivos involucrados | Dependencias | Complejidad | Riesgos | Pruebas necesarias | Criterios de aceptación | Reversión |
|---|---|---|---|---|---|---|---|---|
| **4.1.1** | Modelo de dominio y transiciones de estado | `features/review/mod.rs`, `model.rs`, `features/mod.rs` | Ninguna | **Baja** | Sobre-diseño especulativo (mitigar manteniendo solo el MVP). | Tests unitarios #1, #18. | Compila sin código muerto; `fmt`, `clippy -D warnings`, `test` en verde. | Borrar `src/features/review/` y revertir línea en `features/mod.rs`. |
| **4.1.2** | Identidad de contexto y fingerprinting híbrido | `git/{models,parsers,status_diff,mod}.rs`, `features/review/fingerprint.rs` | 4.1.1 | **Media** | Fallo en repos SHA-256 o *edge cases* de `porcelain=v2` en renames/unborn. | Tests #2, #3, #15, #17 + regresión completa Etapa 3.1. | Paridad exacta con `git hash-object`; 0 spawns extra en `get_working_summary_with_cancel`. | Revertir commit 4.1.2 (UI intacta). |
| **4.1.3** | Persistencia local SQLite WAL | `persistence/reviews.rs`, `persistence/mod.rs` | 4.1.1 | **Baja** | Esquema no idempotente o bloqueo entre instancias. | Tests #12, #13, #18. | Tablas aisladas; corrupción no afecta `projects`/`settings`; límites 64/10k/30d probados. | Revertir commit 4.1.3 (tablas ignoradas si ya existían). |
| **4.1.4** | Integración con estado de app y tareas asíncronas | `jobs/mod.rs`, `features/review/actions.rs`, `app/{mod,runtime}.rs`, `workspace/actions.rs`, `changes/{mod,actions}.rs` | 4.1.1–4.1.3 | **Media** | Condiciones de carrera al cambiar rápido de repo/rama o al editar externamente. | Tests #4–#11, #14, #17, #19. | 0 bloqueo en hilo UI; 0 writes por frame; debounce `150 ms` + flush en `on_exit`. | Revertir commit 4.1.4. |
| **4.1.5** | Integración visual mínima en egui | `changes/{view,diff_view}.rs`, `app/runtime.rs` | 4.1.4 | **Baja–Media** | Saturación horizontal en toolbar estrecha (`ToolbarDensity::Compact`). | Revisión visual manual en Light/Dark y ancho `< 820 px`; tests UI existentes. | Sin nuevos colores ni pantallas; `Siguiente pendiente` y modal de reset funcionales; `clippy` limpio. | Revertir commit 4.1.5 (lógica intacta). |
| **4.1.6** | Pruebas de integración y benchmark de 1,000 archivos | `src/stage4_tests.rs`, `src/perf_baseline.rs` | 4.1.1–4.1.5 | **Baja** | Flakiness temporal en pruebas de *racy-mtime* en CI lento. | Suite completa #1–#19 + `stage3_benchmark_suite` + tamaño binario. | Cumple presupuesto §13.2; 0 regresiones en los 127 tests previos. | Revertir commit 4.1.6. |

---

## 17. Riesgos y decisiones pendientes

### 17.1 Riesgos técnicos y mitigaciones

| Riesgo | Impacto | Probabilidad | Mitigación |
|---|---|---|---|
| `core.autocrlf=true` o clean filter transforma bytes al hacer `git add` | Falso `Outdated` (nunca falso `Reviewed`) | Media | `WorktreeContentIdentity` distingue `RawBlobOid` de `GitIndexOid`; `is_unsplit()` falla seguro a `Outdated`. |
| `git status --porcelain=v2` ejecuta filtros clean configurados | Efecto secundario del propio Git en repos con filtros | Baja | Documentado; `compute_file_fingerprints` usa `--no-filters` y añade **0** ejecuciones adicionales. |
| Repositorios Git con `objectFormat = sha256` | OID incompatible | Baja | Resuelto en 4.1.2 vía `git rev-parse --show-object-format` y `GitObjectFormat::Sha256` (validado en test real). |
| Archivos muy grandes (`> 256 MB`) | Latencia o CPU en hashing | Baja | Límite pre-hash (0 spawns) y en vuelo (streaming 64 KB) → `WorktreeContentIdentity::Unverifiable`. |
| Contención SQLite WAL con varias instancias abiertas | Retardo puntual de guardado | Baja | `busy_timeout = 5000`, `PRAGMA foreign_keys = ON`, cola FIFO y `UPSERT` por fila (Etapa 4.1.3). |
| Symlinks, submódulos o rutas especiales (`\n`, `"`, `\`) | Hash equivocado o escape de repo | Baja | Resuelto en 4.1.2 con `inspect_contained_worktree_entry`, `read_link`, gitlink check y fallback streaming. |
| Modificaciones concurrentes externas entre `before_stat` y `after_stat` con igual tamaño y granularidad gruesa de `mtime`/`ctime` | Ventana teórica muy estrecha | Muy baja | Se compara `(len, modified, dev, ino, ctime, ctime_nsec)`; se documenta la limitación inherente de FS sin snapshots. |

### 17.2 Estado de decisiones arquitectónicas

**Aprobadas:**
1. Persistencia en SQLite WAL existente (`review_sessions` y `review_files`).
2. Sesiones independientes por `(worktree_root, branch_key)` con validación de `repo_common_dir`.
3. Conservar `Reviewed` tras commit parcial únicamente si la huella y alcance efectivamente revisados permanecen idénticos.
4. Mantener estado expandido/colapsado de tarjetas al marcar como revisado.
5. Filtro segmentado compacto integrado en la barra actual de `Changes`.
6. Corrección independiente de **H-1** antes de iniciar **4.1.1**.
7. No implementar criptografía SHA-1/SHA-256 manual; usar `porcelain=v2` + `git hash-object --stdin-paths` (sin `-w`).

**Pendientes para Etapa 4.1.4+:**
1. Integrar `ReviewStore` en un hilo escritor dedicado fuera del hilo principal con cola FIFO, debounce de `150 ms`, cancelación y flush final acotado a `500 ms` en `on_exit()`.
2. Definir política de recarga automática ante `StaleSessionVersion` cuando dos instancias de `GitViewerRust` editan simultáneamente la misma sesión.
3. Evaluar si los benchmarks de `git hash-object --stdin-paths` sobre 1,000 archivos unstaged en Windows/Linux/macOS justifican cualquier optimización adicional.
4. Confirmar el tratamiento exacto de `StageFilter` (`StagedOnly`/`UnstagedOnly`) cuando un archivo `MM` tiene ambas tarjetas visibles en `Changes`.
5. Verificar en CI remoto (GitHub Actions: Linux, macOS, Windows) la compilación y pruebas multiplataforma (no ejecutables desde este sandbox offline).

---

## 18. Recomendación sobre preparación para continuar a 4.1.4

**Estado actual:** **Etapa 4.1.3 completada y detenida a la espera de aprobación.**

- **Esquema SQL v1 definitivo** creado e idempotente en `src/persistence/reviews.rs` (`review_sessions` y `review_files`), con `PRAGMA foreign_keys = ON` activado y verificado en cada conexión.
- **Control optimista de concurrencia** (`session_epoch` + `mutation_version` en transacciones `BEGIN IMMEDIATE`) validado con dos conexiones SQLite WAL reales y sin resurrección de sesiones eliminadas o reseteadas.
- **Límites (`64` sesiones / `10,000` archivos / TTL `30` días / gracia `1 h`)** con protección explícita de sesión activa y error `StorageLimitReached` sin pérdida de datos.
- **24 escenarios obligatorios cubiertos** (**160 passed, 0 failed, 4 ignored**; `cargo clippy -- -D warnings` limpio; `0` dependencias nuevas; `db_after_checkpoint = 356,352 B` para 1,000 archivos; `load_1000 = 1.024 ms`).
- **Recomendación:** **LISTO (GO)** para iniciar **Etapa 4.1.4** (coordinación asíncrona, hilo escritor con debounce `150 ms` y flush acotado `500 ms`) una vez recibida aprobación.
