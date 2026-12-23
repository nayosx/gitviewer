# OPTIMIZATION_PROGRESS.md — GitViewerRust Etapa 1

Estado de la etapa: **Completada y verificada**  
Rama base: `main` (`e7a1657`)  
Toolchain: `rustc 1.100.1` / `cargo 1.100.1`, macOS (sandbox con `DEVELOPER_DIR=/Library/Developer/CommandLineTools`)

---

## 1. Resumen de restricciones aplicadas

- **Cero nuevas dependencias** (`Cargo.toml` y `Cargo.lock` intactos).
- **Cero cambios visuales** en la interfaz (layout, colores, temas, navegación, componentes).
- **Cero refactorizaciones masivas** de `src/main.rs` o `src/git.rs`; se agregaron 3 módulos de núcleo pequeños y cohesivos (`src/repo_path.rs`, `src/git_exec.rs`, `src/task_coord.rs`) y 2 módulos exclusivos de pruebas (`src/perf_baseline.rs`, `src/stage1_tests.rs`).
- **Compatibilidad multiplataforma** (`Windows`, `Linux`, `macOS`) y compilación 100% `--offline --locked`.
- **Sin modificación de archivos de tema/UI no relacionados** (warnings preexistentes de `clippy` en `rustc 1.100.1` documentados en §8).

---

## 2. Problemas identificados (auditoría sobre `e7a1657`)

### P0 — 3.1 Tratamiento literal de rutas
- Solo `stage_files` (`src/git.rs:860-898`) usaba `:(literal)`.
- Operaciones vulnerables (solo `--` sin `--literal-pathspecs`): `stage_file`, `unstage_file` (con y sin HEAD), `discard_file_changes` (`stash_first=true` y `is_untracked=false`), `resolve_file_write_and_stage`, `resolve_delete_modify_conflict` (`KeepOurs`, `KeepTheirs`, `DeleteFile`).
- `stage_files` no pipeaba `stdout`/`stderr`, ocultando errores de Git.

### P0 — 3.2 Errores silenciosos
- `get_working_diff`: `.unwrap_or_default()` ocultaba fallos de `git diff` y `git diff --cached`.
- `read_untracked_file`: `.ok()?` descartaba archivos untracked ante errores de lectura/permisos.
- `get_commit_details`: `.unwrap_or_default()` ocultaba fallos de `diff-tree --numstat` y `git show`; `remote_branches_containing_commit` ocultaba fallos de consulta remota.
- `has_head`: `.is_ok()` confundía rama sin commits (unborn HEAD) con repositorio corrupto.
- `list_branch_catalog`: `.unwrap_or_default()` en `refs/remotes/` y `list_tags`.
- `revert_commit`: ignoraba fallo de `git revert --abort`.
- `resolve_delete_modify_conflict`: ocultaba errores reales de `checkout --ours` si el archivo existía.
- `list_stashes`: `.unwrap_or_default()` si fallaba `stash show`.
- `search_in_repo`: `Err(_) => break` silencioso al leer salida de `git grep`.
- `diff_parser.rs`: no diferenciaba binarios modificados, `too_large` ni errores de lectura.

### P0 — 3.3 Seguridad del sistema de archivos
- Validación fragmentada (sin helper único de contención de repositorio).
- `resolve_file_write_and_stage` y `discard_file_changes` seguían symlinks y permitían rutas dentro de `.git/`.
- `discard_file_changes` no eliminaba symlinks untracked rotos (`is_file()`/`exists()` retornan `false`).
- `load_file_preview` hacía `.trim()` sobre `rel_path`, tenía TOCTOU en `exists()` y no validaba `is_file()`.
- `OpenExplorer` / `OpenInEditor` unían rutas sin validar contención.

### P0 — 3.4 Resolución de conflictos
- `spawn_save_conflict_resolution` limpiaba `cached.dirty = false` antes de escribir y no lo restauraba al fallar.
- Sin detección de modificaciones externas (`mtime`/`len`/hash).
- Escritura no atómica (`fs::write` trunca en sitio).
- Sin diferenciación entre fallo de escritura y fallo posterior en `git add`.
- `load_from_disk` sin tope de tamaño, usaba `from_utf8_lossy` (corrompía archivos no-UTF-8) y fallaba con UTF-8 BOM antes de `<<<<<<<`.
- `merge_view.rs` permitía editar/elegir bloques mientras una operación de guardado estaba en curso.

### P1 — 4. Centralización de ejecución Git (`GitExecutor`)
- 8 sitios de `Command::new("git")` repartidos entre `src/git.rs` y `src/search.rs`.
- `search_in_repo` carecía de `apply_macos_path`, leía `stderr` solo al EOF (riesgo de deadlock por buffer lleno), sin tope por línea, sin timeout ni cancelación.
- `run_git` no fijaba `LC_ALL=C` aunque `create_manual_stash`, `stash_working_tree`, `discard_file_changes` y `delete_local_branch` inspeccionaban mensajes en inglés.
- Sin `GIT_OPTIONAL_LOCKS=0` para lecturas ni `GCM_INTERACTIVE=never`.
- Sin redacción de credenciales en URLs/tokens de errores.
- `run_git_network` omitía `child.wait()` en error de `try_wait()` y `.join()` podía colgar por procesos nietos.
- Sin serialización de escrituras por repositorio / `git-common-dir` (worktrees).

### P1 — 5. Concurrencia y tareas en segundo plano
- `GitActionResult` y `BranchActionResult` carecían de `request_id`.
- `drain_git_actions` y `drain_branch_actions` limpiaban `is_running_git_action` **antes** de verificar `project_id`, habilitando carreras de escritura (`index.lock`).
- `select_project` limpiaba `running_git_action_label` pero dejaba `is_running_git_action = true`, bloqueando otros proyectos.
- Sin consolidación de recargas repetidas, sin cancelación de lecturas obsoletas ni límite de concurrencia.
- Lecturas síncronas bloqueantes en el hilo de UI: `load_file_preview`, `ParsedConflictFile::load_from_disk`, y `remote_branches_containing_commit` en `RollbackTo`.
- `update()` omitía `pending_save_search_exclude_at` en `next_wake`.

### P1 — 6. Optimizaciones de rendimiento de bajo riesgo
- Doble llamada a `search_in_diffs` en `drain_repo_loads`.
- `ExcludeMatcher::compile(...).rule_count()` ejecutado cada frame en `src/search_view.rs`.
- `filtered_diff_indices()` llamado dos veces por frame en `Changes`.
- `render_working_tab` clonaba `unstaged_paths: Vec<String>` en cada frame.
- `collapsed_files`, `expanded_large_files` y `expanded_conflict_contexts` crecían sin poda entre refrescos.
- `suggest_next_semver_tags` ejecutado cada frame con el modal de creación de tag abierto.

---

## 3. Problemas corregidos

### Lote 2 — Integridad (P0)
- **`src/repo_path.rs` (nuevo)**: `PathSecurityError`, `validate_relative_path` (sin `.trim()`, bloquea `\0`, `..`, absolutas y `.git`), `canonicalize_repo_root`, `resolve_existing_repo_file`, `resolve_repo_path_for_write` (rechaza symlink destino y escape en ancestros), `resolve_repo_path_for_delete` (elimina symlinks rotos validando ancestros), `resolve_repo_path_for_external_open`, `FileFingerprint` (FNV-1a 64-bit), y `atomic_write_file` (archivo temporal hermano, preservación de permisos, `sync_all`, `fs::rename` en Unix y `MoveFileExW` en Windows).
- Integración de `repo_path` en `src/search.rs`, `src/merge_parser.rs`, `src/git.rs`, `src/search_view.rs`, y `src/main.rs` (`OpenExplorer`/`OpenInEditor`).
- **Pathspecs literales**: helpers `run_git_literal_pathspecs` / `run_git_literal_pathspecs_c_locale` (`--literal-pathspecs`) aplicados en `stage_file`, `stage_files` (corrigiendo también pipe de `stdout`/`stderr` y sin doble `:(literal)`), `unstage_file`, `discard_file_changes`, `resolve_file_write_and_stage_checked`, `resolve_delete_modify_conflict`, y nuevo helper `get_file_diff`.
- **Errores explícitos**: propagación real en `get_working_diff` / `get_working_diff_with_cancel`, `read_untracked_file` (`read_error`), `get_commit_details` (`numstat`, `show`, `remote_check_error` mostrado en `src/history_modals.rs`), `has_head_checked`, `list_branch_catalog`, `revert_commit` (verifica `revert --abort`), `resolve_delete_modify_conflict`, `list_stashes`, y `search_in_repo_cancellable`.
- **`src/diff_parser.rs`**: agregado `FileDiffKind` (`Text`, `Unchanged`, `Binary`, `TooLarge`, `Error`), detección de `Binary files ... differ` / `GIT binary patch`, y parseo más seguro de encabezados `diff --git a/... b/...`.
- **Resolución de conflictos**: `MAX_CONFLICT_FILE_BYTES = 16 MB`, rechazo estricto de no-UTF-8 (`non_utf8 = true`, sin corrupción lossy), preservación de UTF-8 BOM en línea 1, conteo robusto de `CRLF`/`LF`, `disk_fingerprint`/`ack_external_fingerprint`/`edit_revision`, `ConflictResolveError` (`InvalidPath`, `ExternalModification`, `WriteFailed`, `StageFailedAfterWrite`), `conflict_save_tx`/`rx` en `src/main.rs` conservando `dirty = true` ante fallo o modificación externa, y bloqueo de edición/elección en `src/merge_view.rs` mientras `git_action_busy == true`.
- Corregido `clippy::octal_escapes` en test de `src/search.rs`.

### Lote 3 — Centralización Git (`GitExecutor`) y locks (P1)
- **`src/git_exec.rs` (nuevo)**: `GitError` tipado (`GitNotAvailable`, `InvalidRepository`, `Timeout`, `Cancelled`, `Authentication`, `PermissionDenied`, `Conflict`, `Execution`, `OutputLimitExceeded`), `CancelToken`, `GitOpKind` (`Read`, `Write`, `NetworkRead`, `NetworkWrite` — las escrituras nunca se cancelan automáticamente), `GitCommandSpec`, `GitExecutor` (`GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, `GIT_OPTIONAL_LOCKS=0` en lecturas, `LC_ALL=C` configurable, `apply_macos_path`, `CREATE_NO_WINDOW`, polling adaptativo, `kill()` + `wait()` en timeout/cancelación/error de `try_wait()`, espera acotada en pipes), `redact_credentials`, `run_streaming_lines` (drenaje concurrente de `stderr`, tope por línea de 64 KiB, parada temprana), y `RepoLockManager` 100% safe (`Mutex<bool> + Condvar`) por `git-common-dir` canónico (caché acotada a 256 entradas) para serializar escrituras en repositorios y worktrees enlazados.
- Migración de `src/search.rs` (`search_in_repo_cancellable`) y `src/git.rs` (`run_git`, `run_git_c_locale`, `run_git_network_with_kind`, `run_git_literal_pathspecs*`, `get_working_diff_with_cancel`, `stage_files`, `commit_staged_with_options`, `check_git_installed`, `merge_branch`) a `GitExecutor`, con `lock_repo_write` en todos los puntos de entrada mutantes (y helpers `*_unlocked` para `stage_file`, `rename_local_branch`, `delete_local_branch` evitando auto-deadlock).
- **Fast-path de `GitExecutor`**: tras detectar una regresión en el benchmark intermedio (`full_repo_load` subió de `151.01 ms` a `330.81 ms` por polling `sleep(2ms..40ms)` + 2 hilos en comandos locales sin timeout ni cancelación), se agregó un camino rápido que drena `stderr` en 1 hilo auxiliar, lee `stdout` directamente en el hilo llamador y espera con `child.wait()` (0 ms de polling), además de micro-backoff (`250µs..20ms`) cuando sí hay timeout o cancelación. También se añadió `resolve_existing_repo_file_with_root` para reutilizar `canon_repo` al leer archivos untracked en `get_working_diff_with_cancel`.

### Lote 4 — Concurrencia y tareas en segundo plano (P1)
- **`src/task_coord.rs` (nuevo)**: `ReadSlot`, `ConcurrencyGate` (límite 6 lecturas concurrentes sin hilos permanentes en reposo), `TaskCoordinator` (IDs únicos monotónicos, cancelación de lecturas por slot y global sin tocar escrituras, consolidación de `RepoLoad` repetidos para `(project_id, ignore_whitespace)`, y tracking exclusivo por proyecto de acciones mutantes).
- En `src/main.rs` y `src/history_modals.rs`: `action_tx/rx` y `branch_action_tx/rx` ahora transportan `(u64, ...)` y `ConflictSaveResult` incluye `request_id: u64` (32 spawners actualizados). `is_running_git_action` y `running_git_action_label` se derivan mediante `sync_action_busy_view()` desde `TaskCoordinator`.
- `drain_git_actions`, `drain_branch_actions` y `drain_conflict_saves` validan `(project_id, request_id)` antes de modificar estado de UI.
- `select_project` y `clear_active_project` cancelan lecturas obsoletas (`cancel_all_reads()`) sin cancelar escrituras activas ni bloquear el nuevo proyecto.
- Todos los loaders de lectura (`RepoLoad`, `TextSearch`, `HistoryLoad`, `StashList`, `CommitDetail`, `BranchList`, `GraphLoad`) usan `TaskCoordinator` + `ConcurrencyGate` + `CancelToken`.
- Lecturas movidas fuera del hilo de UI: `FilePreview` (`preview_tx/rx`), `ConflictLoad` (`conflict_load_tx/rx`), y verificación de ramas remotas en `RollbackTo` (`rollback_remote_tx/rx`).
- `update()` incluye `pending_save_search_exclude_at` en `next_wake`.

### Lote 5 — Optimizaciones de bajo riesgo (P1)
- Eliminada doble llamada a `search_in_diffs` en `drain_repo_loads`.
- Cacheado `ExcludeMatcher::compile(...).rule_count()` en `GitDiffApp::cached_exclude_rule_count` (`src/search_view.rs`).
- Calculado `filtered_diff_indices()` una sola vez por frame en `Changes`, compartido entre `render_diff_toolbar` y `render_working_tab`.
- Eliminada asignación por frame de `unstaged_paths: Vec<String>` en `render_working_tab`.
- Poda de claves obsoletas en `collapsed_files`, `expanded_large_files` (`migrate_collapse_state_for_refresh`) y `expanded_conflict_contexts` (`drain_repo_loads`).
- Cacheado `suggest_next_semver_tags` dentro de `CreateTagModalState` (actualizado al abrir modal y al llegar `branch_catalog`).

---

## 4. Archivos modificados y creados

### Creados
- `src/repo_path.rs`
- `src/git_exec.rs`
- `src/task_coord.rs`
- `src/stage1_tests.rs` (`#[cfg(test)]`)
- `src/perf_baseline.rs` (`#[cfg(test)]`, `#[ignore]`)
- `OPTIMIZATION_PROGRESS.md`

### Modificados
- `src/main.rs`
- `src/git.rs`
- `src/search.rs`
- `src/search_view.rs`
- `src/merge_parser.rs`
- `src/merge_view.rs`
- `src/diff_parser.rs`
- `src/history_modals.rs`
- `src/branch_modals.rs`

Sin cambios en `Cargo.toml`, `Cargo.lock`, `src/theme.rs`, `src/ui/`, `src/db.rs` ni `src/icons.rs`.

---

## 5. Pruebas agregadas

- **`src/repo_path.rs`**: validación de rutas (espacios, Unicode, corchetes, `.git`, traversal, `\0`), escritura atómica preservando permisos sin archivos temporales residuales, contención de symlinks en lectura/escritura/borrado (`#[cfg(unix)]`), detección de cambios por fingerprint.
- **`src/git_exec.rs`**: redacción de credenciales en URLs y cabeceras `Bearer`, timeout real matando y cosechando proceso lento (`#[cfg(unix)]`), cancelación cooperativa con `CancelToken` (`#[cfg(unix)]`), límite de salida `OutputLimitExceeded`.
- **`src/task_coord.rs`**: respuesta obsoleta no limpia acción más reciente ni de otro proyecto, consolidación de recargas repetidas y cancelación al cambiar de repo, `ConcurrencyGate` respetando límite de concurrencia.
- **`src/stage1_tests.rs`**: suite de regresión de los 13 escenarios (nombres especiales con espacios/corchetes/`-leading`/Unicode/anidados/`glob*.txt`/`:colon.txt`/`?(q).txt`, errores de diff y clasificación binaria/`too_large`/`read_error`/cancelado, cancelación de `git grep`, modificación externa en conflictos, escritura exitosa + fallo de `git add` con `.git/index.lock` y reintento, fallo de escritura, symlinks internos/externos/rotos, unborn HEAD, detached HEAD, no-deadlock en `stash_first`, CRLF/LF/UTF-8 BOM/no-UTF-8, escrituras concurrentes en repo principal + `git worktree add`, `cancel_all_reads` sin afectar escrituras).

---

## 6. Métricas anteriores y posteriores

| Métrica | Línea base (antes) | Intermedio (polling) | Después (fast-path) | Notas |
|---|---|---|---|---|
| Tests unitarios/integración (`cargo test --offline --locked`) | 69 passed (1.19s) | 89 passed (2.69s) | **89 passed, 1 ignored (1.88s)** | +20 tests de regresión nuevos (todos pasando) |
| Tamaño binario release (`target/release/GitViewerRust`) | 7.5M | 7.7M | **7.7M** | +0.2M (+2.7%) |
| Carga completa de repo (mediana, 5 corridas) | **151.01 ms** | 330.81 ms | **144.36 ms** (−4.4%) | Repo sintético: 40 commits, 120 archivos, 25 mod, 10 staged, 10 untracked, 1 archivo 400 KB |
| `get_working_diff` + parseo (mediana) | **66.32 ms** | 132.41 ms | **66.66 ms** (+0.5%) | Paridad total con validación de rutas y sin errores silenciosos |
| `search_in_diffs` (mediana) | **0.02 ms** | 0.02 ms | **0.02 ms** | Sin regresión |
| `search_in_repo` (`git grep`, mediana) | **15.58 ms** | 18.11 ms | **15.76 ms** (+1.2%) | Ahora con drenaje concurrente de `stderr`, tope por línea, timeout y `CancelToken` |
| Procesos Git lanzados por carga de repo | **9–11 secuenciales** (sin consolidación) | — | **9–11 secuenciales** (consolidados en una sola recarga si se solapan) | — |
| RAM/CPU en reposo y fluidez GUI interactiva | No medible en sandbox headless | No medible | No medible en sandbox headless | Limitación del entorno (sin sesión gráfica interactiva) |

---

## 7. Decisiones arquitectónicas

- Se priorizó `std` sin agregar crates externos ni runtimes async (sin Tokio).
- `RepoLockManager` usa `Arc<(Mutex<bool>, Condvar)>` en lugar de `unsafe` para garantizar serialización 100% safe por `git-common-dir`.
- `is_running_git_action` y `running_git_action_label` se mantienen como espejos derivados de `TaskCoordinator` para evitar tocar ~160 sitios de UI en modales existentes.
- Se preservó compatibilidad con wrappers públicos existentes (`get_working_diff`, `search_in_repo`, `resolve_file_write_and_stage`) usados por pruebas y módulos internos.

---

## 8. Limitaciones encontradas

- **Clippy preexistente**: `cargo clippy --offline --all-targets -- -D warnings` reporta 47 errores preexistentes en archivos no relacionados de la base (`db.rs`, `theme.rs`, `graph_view.rs`, `ui/buttons.rs`, etc.) bajo `rustc 1.100.1`; **0 warnings/errores en los 5 módulos nuevos** (`repo_path.rs`, `git_exec.rs`, `task_coord.rs`, `stage1_tests.rs`, `perf_baseline.rs`) y 0 warnings en `cargo build --offline --locked`.
- **Sandbox macOS**: requiere `DEVELOPER_DIR=/Library/Developer/CommandLineTools` en terminal; no afecta el código de producción.
- **Compilación cruzada Windows**: la rama `#[cfg(windows)]` (`MoveFileExW`) no pudo compilarse/ejecutarse localmente en macOS, pero utiliza únicamente la API estándar de `kernel32` siguiendo la misma convención FFI ya existente en `src/i18n.rs`.
- **Mediciones GUI**: no es posible medir FPS, RAM/CPU en reposo ni interacción visual real en entorno headless sin display.

---

## 9. Trabajo pendiente y recomendaciones para Etapa 2

1. Reducir procesos Git secuenciales en `spawn_repo_load` (actualmente 9–11) combinando consultas (`for-each-ref` + `status --branch --porcelain=v2 -z` podría bajarlo a 4–5 procesos por carga).
2. Virtualizar listas grandes que aún usan `ScrollArea::show` (`log_commits` en `history_modals.rs`, `working_files` en `render_files_modal`, líneas de contexto en `merge_view.rs`, y filas con `word_wrap` en `diff_view.rs`).
3. Evaluar caché ligero (LRU acotado) de `LayoutJob` / tokenización de sintaxis en `diff_view.rs` y `search_view.rs` para repos con archivos muy grandes.
4. Migrar progresivamente los mensajes residuales en español fijo de `src/git.rs` hacia `i18n::t`.
5. Almacenar una sola representación en `FileDiff` o construir `unified_rows` bajo demanda para reducir consumo de RAM en diffs masivos.
6. Resolver los 47 avisos preexistentes de `clippy` en un lote dedicado de mantenimiento (sin mezclar con cambios de estabilidad).
7. Ejecutar verificación manual e integración CI en Windows (`x86_64-pc-windows-gnu`) y Linux para validar `MoveFileExW`, `CREATE_NO_WINDOW` y comportamiento de rutas especiales en NTFS/ext4.

---

# Etapa 2: Arquitectura modular y reducción de deuda técnica

Estado de la etapa: **Completada y verificada**  
Base: resultado verificado de la Etapa 1 (`89 passed, 1 ignored`, binario release `7.7M`, `full_repo_load = 144.36 ms`, `working_diff_parse = 66.66 ms`, `search_in_diffs = 0.02 ms`, `search_in_repo = 15.76 ms`).

## Fases

| Fase | Descripción | Estado |
|---|---|---|
| 2.1 | Inventario arquitectónico | Completada |
| 2.2 | `src/jobs/`, `src/platform/` y modularización de `src/git/` | Completada (`89 passed, 1 ignored`) |
| 2.3 | Modularización de `src/persistence/` (desde `src/db.rs`) | Completada (`89 passed, 1 ignored`) |
| 2.4 F1 | `src/features/graph/` y `src/features/search/` | Completada (`89 passed, 1 ignored`) |
| 2.4 F2 | `src/features/history/` y `src/features/branches/` | Completada (`89 passed, 1 ignored`) |
| 2.4 F3 | `src/features/conflicts/` y `src/features/changes/` | Completada (`89 passed, 1 ignored`) |
| 2.4 F4 | `src/features/workspace/`, `src/features/settings/` y `src/features/shortcuts/` | Completada (`89 passed, 1 ignored`) |
| 2.5 | `src/app/` y reducción de `src/main.rs` (< 300 líneas) | Completada (`src/main.rs`: 80 líneas; `89 passed, 1 ignored`) |
| 2.6 | Limpieza, pruebas puras, benchmark, `AGENTS.md` y validaciones finales | Completada (`93 passed, 1 ignored`, `clippy`: 47 preexistentes, 0 nuevos) |

## Inventario de tamaños: antes y después

| Archivo / Módulo anterior | Líneas antes | Ubicación nueva | Líneas después |
|---|---:|---|---:|
| `src/main.rs` | 9,034 | `src/main.rs` + `src/app/{state,mod,runtime}.rs` | **80** (`app/`: 1,418) |
| `src/git.rs` | 5,810 | `src/git/{mod,executor,paths,models,runner,parsers,status_diff,staging,commits,branches,tags,remotes,stash,merge,tests}.rs` | modular (máx `executor.rs`: 972) |
| `src/git_exec.rs` | 996 | `src/git/executor.rs` | 972 |
| `src/repo_path.rs` | 712 | `src/git/paths.rs` | 712 |
| `src/task_coord.rs` | 368 | `src/jobs/mod.rs` | 368 |
| `src/db.rs` | 2,502 | `src/persistence/{mod,paths,settings,projects,shortcuts,migration,tests}.rs` | modular (máx `settings.rs`: 844) |
| _(nuevo)_ | — | `src/platform/{mod,dialogs,launcher,terminal,tests}.rs` | 1,714 |
| `src/graph_layout.rs` + `src/graph_view.rs` | 1,353 + layout | `src/features/graph/{mod,layout,view,actions}.rs` | 2,047 |
| `src/search.rs` + `src/search_view.rs` | 1,285 + 1,256 | `src/features/search/{mod,engine,view,actions}.rs` | 3,042 |
| `src/history_modals.rs` | 1,337 | `src/features/history/{mod,actions,modals}.rs` | 1,989 |
| `src/branch_modals.rs` | 2,939 | `src/features/branches/{mod,actions,modals}.rs` | 4,725 |
| `src/merge_parser.rs` + `src/merge_view.rs` | 697 + 1,538 | `src/features/conflicts/{mod,parser,view,modals,actions}.rs` | 3,167 |
| `src/diff_parser.rs` + `src/diff_view.rs` | 675 + 1,220 | `src/features/changes/{mod,parser,diff_view,actions,view}.rs` | 4,014 |
| _(desde `main.rs`)_ | — | `src/features/workspace/{mod,actions,view}.rs` | 1,331 |
| `src/settings_modal.rs` | 973 | `src/features/settings/{mod,actions,modal}.rs` | 1,169 |
| `src/shortcuts_modal.rs` | 629 | `src/features/shortcuts/{mod,actions,modal}.rs` | 1,059 |

## Acoplamientos y desubicaciones resueltos

1. Código específico de SO (`open_in_explorer`, `open_in_editor`, `open_in_terminal*`, diálogos `rfd`, `CREATE_*`, `apply_macos_path`) extraído fuera de `src/git/` hacia `src/platform/`.
2. `render_discard_confirm_modal` movido de `history_modals.rs` → `src/features/changes/view.rs`.
3. `render_finish_merge_modal` y `render_abort_merge_confirm_modal` movidos de `branch_modals.rs` → `src/features/conflicts/modals.rs`.
4. `spawn_cherry_pick` movido de `history_modals.rs` → `src/features/history/actions.rs`.
5. `filter_and_sort_shortcuts` (+ su prueba unitaria) movido de `main.rs` → `src/features/shortcuts/mod.rs`.
6. Eliminados los 5 `use super::*;` de código de producción (`branch_modals.rs`, `history_modals.rs`, `search_view.rs`, `settings_modal.rs`, `shortcuts_modal.rs`); no queda ningún `use super::*;` fuera de `#[cfg(test)]`.
7. Contratos temporales eliminados: sin `mod` antiguos ni re-exports puente en `src/main.rs`.
8. `Cargo.toml`, `Cargo.lock`, `src/ui/` y `src/icons.rs` permanecen sin cambios (`git diff --stat` vacío).

## Pruebas puras agregadas en Etapa 2

- `features::workspace::tests::parse_hex_color_valid_and_invalid`
- `features::workspace::tests::duplicate_names_and_titles_and_tags`
- `features::changes::actions::tests::migrate_collapse_state_preserves_moved_and_prunes_removed`
- `features::branches::actions::tests::format_remote_action_error_distinguishes_auth_and_regular`

## Validaciones finales (macOS, `DEVELOPER_DIR=/Library/Developer/CommandLineTools`)

- `cargo fmt --all -- --check`: **OK** (0 diferencias).
- `cargo check --offline --locked`: **OK** (0 errores, 0 warnings).
- `cargo test --offline --locked`: **93 passed, 1 ignored** (5.04s en la última corrida tras corrección de 2 detalles de clippy).
- `cargo build --offline --locked`: **OK** (3.85s).
- `cargo build --release --offline --locked`: **OK** (22.45s, binario `target/release/GitViewerRust` = **7.7M**).
- `cargo clippy --offline --all-targets -- -D warnings`: **47 errores preexistentes** (mismo conteo exacto que Etapa 1; se corrigieron 2 detalles introducidos al dividir: `#[cfg_attr]` duplicado en `src/persistence/mod.rs` y línea vacía tras doc comment en `src/features/changes/actions.rs`).

## Comparativa de rendimiento (`perf_baseline_suite`, release)

| Métrica | Pre-Etapa 1 | Post-Etapa 1 | Post-Etapa 2 | Δ vs Etapa 1 |
|---|---:|---:|---:|---:|
| `full_repo_load_median_ms` | 151.01 ms | 144.36 ms | **143.90 ms** | -0.46 ms (-0.3%) |
| `working_diff_parse_median_ms` | 66.32 ms | 66.66 ms | **66.68 ms** | +0.02 ms (+0.03%) |
| `search_in_diffs_median_ms` | — | 0.02 ms | **0.02 ms** | 0.00 ms |
| `search_in_repo_median_ms` | 15.58 ms | 15.76 ms | **15.55 ms** | -0.21 ms (-1.3%) |
| Binario release (`GitViewerRust`) | 7.5M | 7.7M | **7.7M** | 0.0M |

## Limitaciones y notas

- Verificación ejecutada únicamente en **macOS** (`aarch64-apple-darwin`) en entorno sin display (no se midieron FPS, RAM/CPU en reposo ni inspección visual GUI en vivo).
- Las ramas `#[cfg(windows)]` y `#[cfg(target_os = "linux")]` no se compilaron ni ejecutaron localmente en macOS.
- El árbol `src/features/branches/` y `src/features/changes/` conserva `impl GitDiffApp` para sus métodos de acciones/modales, evitando introducir Traits/Event Bus innecesarios o copias de estado en esta etapa.

## Próximo paso recomendado (Etapa 3)

- Reducir procesos Git por recarga (`spawn_repo_load`), virtualizar listas restantes (`log_commits`, `working_files`, contexto de conflictos y filas con `word_wrap`), evaluar caché LRU de `LayoutJob`/sintaxis, y considerar un motor de carga diferida de diffs (`FileDiff` con una sola representación o `unified_rows` bajo demanda).
- Limpiar los 47 avisos preexistentes de `clippy` en un lote independiente de mantenimiento.
- Verificar compilación y pruebas en Windows (`x86_64-pc-windows-gnu`) y Linux mediante CI.

---

# Etapa 3: Optimización avanzada de rendimiento, memoria y procesamiento bajo demanda

Estado de la etapa: **Completada y verificada**  
Toolchain: `rustc 1.100.1` / `cargo 1.100.1`, `git 2.50.1`, Apple M2 (8 núcleos, 16 GB RAM, macOS `26.5.2`).  
Documentación detallada y metodología reproducible en [PERFORMANCE.md](PERFORMANCE.md).

## Fases completadas

| Fase | Descripción | Estado |
|---|---|---|
| 3.1 | Instrumentación opcional `perf-metrics` + `stage3_benchmark_suite` (`git fast-import`) y línea base | Completada |
| 3.2 | Carga diferida de diffs (`porcelain=v2`, `--numstat -z`, `DiffLoadState`, estrategia híbrida + lotes por viewport, cancelación por `CancelToken`) | Completada |
| 3.3 | `ByteLruCache` O(1) con presupuesto en bytes (`src/cache.rs`), `FileDiff` canónico (`arena: String` + índices `u32` + inline diff bajo demanda), caché de diffs (32 MB) y previews (8 MB) | Completada |
| 3.4 | Virtualización de `render_files_modal`, `HistoryModalTab::Log` (con caché de filtros), `word_wrap` variable con fast-path ASCII, evitando `lines.join("\n")` en bloques grandes de conflictos | Completada |
| 3.5 | Reducción de procesos Git (`resolve_head_hash_checked`, `for-each-ref` unificado en catálogo de ramas, metadata de commit en paralelo + `git show` diferido) y búsqueda `DiffOnly` en streaming | Completada |
| 3.6 | `detect_language` sin heap, `LexerState` multilínea + tope `4,096 B` + caché LRU de tokens de sintaxis (4 MB, independiente del tema), paginación incremental del grafo (`GraphLayoutCursor`) + `hash_to_idx` O(1) | Completada |
| 3.7 | Arranque con apertura única de SQLite, `load_startup_custom_theme` (0 I/O para temas built-in), carga diferida de shortcuts y comparativa de perfil release (`opt-level = "s"` vs `2` vs `3`) | Completada |
| 3.8 | Suite `src/stage3_tests.rs`, validaciones finales (`fmt`, `check`, `clippy`, `test`, `build`, `build --release`), benchmarks con `/usr/bin/time -l`, `PERFORMANCE.md`, `AGENTS.md` | Completada |

## Resumen comparativo (antes vs. después, release)

| Métrica | Antes | Después | Δ |
|---|---:|---:|---:|
| `PERF_BASELINE` `full_repo_load_median_ms` | 112.57 ms | **108.18 ms** | -3.9% |
| `medium` apertura de repo (lazy vs eager) | 431.08 ms | **75.66 ms** | **-82.4%** |
| `extreme` apertura de repo (lazy vs eager) | 147.72 ms | **65.40 ms** | **-55.7%** |
| `extreme` parseo de diff | 29.03 ms | **1.18 ms** | **-95.9% (24.6×)** |
| `small` / `medium` / `large` heap `FileDiff` | 23 / 604 / 2,434 KB | **6 / 158 / 642 KB** | **-73.6% a -73.9%** |
| `extreme` heap `FileDiff` | 13,919 KB | **2,220 KB** | **-84.0% (6.3×)** |
| `graph_load_ms` (`small`..`extreme`, spawns) | 3 spawns | **2 spawns** (1 en `LoadMore`) | **-16.5% a -36.8%** |
| Peak RSS del runner (`stage3_benchmark_suite`) | No medido | **93.7 MB** (`footprint`: **70.3 MB**) | Incluye fixtures 25k/50k |
| Binario release (`opt-level = "s"`) | 7.7 MB | **7.8 MB** | +0.1 MB (vs 8.3M en `-O2`, 8.8M en `-O3`) |
| Pruebas automatizadas | 95 passed, 1 ignored | **105 passed, 2 ignored** | +10 pruebas nuevas |
| `cargo check --offline --locked` | 0 errores, 0 warnings | **0 errores, 0 warnings** | Limpio |
| `cargo clippy --offline --all-targets -- -D warnings` (bin) | 47 preexistentes | **47 preexistentes** | 0 nuevos |

---

# Etapa 3.1: Consolidación y corrección de regresiones

Estado de la etapa: **Completada y verificada** (base: commit `bca6863`, versión `1.16.19+2026`).  
Cero nuevas dependencias, cero cambios visuales, cero `unsafe`, cero errores/warnings de `clippy --all-targets -- -D warnings`.

## Correcciones P0 y P1 completadas

| Prioridad | Área | Corrección |
|---|---|---|
| **P0 #1** | Rutas en `features/changes/parser.rs` y `features/search/engine.rs` | `unescape_git_c_path` (escapes C + octal UTF-8), `parse_diff_git_header_paths` (comillas/mixto/espacios/Unicode), `parse_diff_file_header_path` (tabulador final en encabezados `+++`/`---`), soporte `rename from/to` y `copy from/to`, `finalize_parsed_file_diff` sintético para renombramientos puros. Fallos de emparejamiento con diff no vacío ahora retornan `DiffLoadState::Error`, nunca `Empty`. |
| **P0 #2** | Carga diferida de renombramientos/copias (`RM`) | `FileDiff.old_path: Option<String>`, asignación estricta de `old_path` solo al meta staged/unstaged con estado `R`/`C` (arregla `RM`), envío deduplicado de `old_path` + `file_path` en `fetch_diff_batch_items`, y flags `-M -C` en `--numstat -z` y `get_files_diff_batch_with_cancel`. |
| **P0 #3** | `GitExecutor::run_streaming_lines` y búsqueda > 64 KB / untracked > 512 KB | `read_stream_line_exact` (`fill_buf`/`consume`) garantiza que descartar líneas largas nunca consuma el byte 0 de la siguiente línea. Búsqueda streaming ampliada a `4 MB` por línea (`SEARCH_MAX_STREAM_LINE_BYTES`) con `compact_match_line` (1,024 chars), streaming de untracked hasta `16 MB` (`MAX_UNTRACKED_SEARCH_BYTES`), e `incomplete_notice` + `cancelled` explícitos en `TextSearchResults`. |
| **P0 #4** | Rechazo por presupuesto en `ByteLruCache` y anti-thrashing | `CacheInsertOutcome { Inserted { evicted }, RejectedOversize }` + `insert_tracked` en `src/cache.rs`. `RejectedOversize` → `DiffLoadState::Error`; expulsados → `cache_evicted_keys` con botón explícito `"Recargar diff"` (elimina ciclos infinitos de carga/expulsión). `Load full diff` unificado para tracked y untracked (`read_untracked_file_single_with_limit` hasta `16 MB`). `active_preview_fallback` evita bucles de recarga en vista previa. |
| **P1 #5** | Cancelación y timeouts de `GitExecutor` | `process_group(0)` + `/bin/kill -KILL -<pgid>` en Unix; `recv_pipe_grace` tipado (`PipeReadError`); `run_streaming_lines_with_truncation` lee en hilo dedicado con `sync_channel(128)` y `recv_timeout` para cancelar aunque stdout no produzca bytes + `wait_child_with_cancel_timeout` tras EOF. |
| **P1 #6** | Paginación incremental del grafo | `GraphRefSnapshot { head_hash, fingerprint }` (FNV-1a 64-bit sobre `git show-ref --head` filtrado por `GraphBranchScope`). Si `skip > 0` y cambian refs entre páginas, `get_commit_graph_log_page` recarga desde `skip = 0` (`invalidated_reset = true`) y `drain_graph_loads` filtra duplicados por `hash_to_idx`. |
| **P1 #7** | Errores silenciosos residuales | Propagación real de `recv_pipe_grace`, `branch_res` e `initial_diffs` en `spawn_repo_load`, `refs_res?`/`remotes_res?` en `load_repo_branches_and_remotes_fast` (bug real detectado por `regression_12`!) y `load_repo_branch_summary`, y errores de lectura/límite en `read_untracked_file_single_with_limit` y búsquedas. |
| **P1 #8** | Clippy = 0 | Resueltos todos los errores de `clippy` (47 bin + 2 test) + 2 `collapsible_if` adicionales en ramas Windows/Linux de `src/platform/terminal.rs` y `src/persistence/paths.rs`, sin `#[allow]` indiscriminados. |
| **P1 #9** | CI multiplataforma independiente | Nuevo [.github/workflows/ci.yml](.github/workflows/ci.yml) separado de `release.yml`, para `push`/`pull_request` en `main` con jobs para Linux (`ubuntu-latest`), macOS (`macos-latest`) y Windows (`windows-latest`, `x86_64-pc-windows-gnu`). |
| **P1 #10** | Mediciones GUI vs runner | Sandbox macOS headless sin display: se midió el runner de benchmarks por separado (`/usr/bin/time -l`) y se documentaron comandos reproducibles para medición GUI real en escritorio en [PERFORMANCE.md](PERFORMANCE.md). |

## Validaciones finales (Etapa 3.1)

- `cargo fmt --all -- --check`: **OK**
- `cargo check --offline --locked`: **OK** (0 errores, 0 warnings)
- `cargo clippy --offline --all-targets -- -D warnings`: **OK** (`No issues found`)
- `cargo test --offline --locked`: **118 passed, 0 failed, 2 ignored** (+13 pruebas de regresión obligatorias en `src/stage3_tests.rs`)
- `cargo build --offline --locked`: **OK**
- `cargo build --release --offline --locked`: **OK** (`target/release/GitViewerRust` = **7.9M**)

## Comparativa vs `bca6863` (release, reposo)

| Métrica | `bca6863` (Etapa 3) | Etapa 3.1 | Δ |
|---|---:|---:|---:|
| `PERF_BASELINE` `full_repo_load_median_ms` | 108.18 ms | **108.10 ms** | -0.07% |
| `PERF_BASELINE` `fast_repo_switch_median_ms` | 47.48 ms | **47.15 ms** | -0.70% |
| `PERF_BASELINE` `working_diff_parse_median_ms` | 45.88 ms | **45.43 ms** | -0.98% |
| `PERF_BASELINE` `search_in_repo_median_ms` | 14.68 ms | **15.06 ms** | +2.6% |
| `lazy_open_ms` (`small` / `medium` / `large` / `extreme`) | 46.05 / 75.66 / 217.38 / 65.40 ms | **47.50 / 76.29 / 204.00 / 56.13 ms** | -14.2% en `extreme` |
| `first_batch8_ms` (`small` / `medium` / `large` / `extreme`) | 14.98 / 15.40 / 18.31 / 22.88 ms | **14.75 / 14.76 / 17.76 / 24.10 ms** | Equivalente |
| `diff_heap_kb` (`small` / `medium` / `large` / `extreme`) | 6 / 158 / 642 / 2,220 KB | **6 / 165 / 670 / 2,226 KB** | +`old_path: Option<String>` |
| `graph_p2_inc_spawns` | 1 | **2** | +1 spawn (`show-ref --head` anti-duplicados) |
| Peak RSS del runner (`/usr/bin/time -l`) | 93.7 MB (`70.3 MB` footprint) | **93.8 MB (`70.4 MB` footprint)** | +0.1 MB |
| Clippy (`--all-targets -- -D warnings`) | 49 errores (47 bin + 2 test) | **0 errores, 0 warnings** | **-100%** |
| Pruebas automatizadas | 105 passed, 2 ignored | **118 passed, 2 ignored** | **+13 regresiones** |

