# PERFORMANCE.md — GitViewerRust Etapa 3

> **Visual Merge Preview:** el arrastre dibuja la referencia flotante sin procesos Git por frame. El análisis del destino señalado usa un debounce de 350 ms, cancelación y una caché temporal de tres segundos; las estadísticas se calculan al abrir la previsualización. La comparación carga metadatos una vez y solicita los diffs individualmente, con límite de salida de 8 MiB por comando y una caché de diffs de 32 MiB. La lista dividida está virtualizada. No se han medido todavía tiempos ni consumo de memoria específicos de esta mejora en repositorios grandes; las cifras históricas siguientes no son mediciones de Visual Merge Preview.

Documento técnico de rendimiento, memoria, cachés, carga diferida y benchmarks reproducibles de **GitViewerRust** (`git_diff_ui`).

---

## 1. Entorno y metodología

- **Hardware**: Apple M2 (8 núcleos), 16 GB RAM (`17179869184` bytes).
- **Sistema operativo**: macOS `26.5.2` (Build `25F84`), `aarch64-apple-darwin`.
- **Toolchain**: `rustc 1.100.1 (20ddd0171 2026-11-25)` / `cargo 1.100.1 (3acc79c0c 2026-11-05)`.
- **Git CLI**: `git version 2.50.1 (Apple Git-155)`.
- **Perfil de compilación**: `release` (`opt-level = "s"`, `lto = "thin"`, `strip = true`, `codegen-units = 1`), compilado 100% `--offline --locked`.
- **Instrumentación opcional**: Feature Cargo `perf-metrics` (`Cargo.toml`) desactivada por defecto en releases normales. Contadores atómicos + guardia RAII en `src/git/executor.rs` (`GIT_SPAWNS`, `GIT_ACTIVE`, `GIT_MAX_CONCURRENT`, `GIT_EXEC_NS`) que miden el número exacto de procesos Git hijos y la concurrencia máxima sin hilos permanentes.
- **Fixtures reproducibles**: Generados dinámicamente con `git fast-import` en directorios temporales (`TempRepoGuard` con limpieza RAII en `Drop`). Ningún repositorio privado del usuario fue utilizado.

### Escenarios de prueba (`src/perf_baseline.rs::stage3_benchmark_suite`)

| Escenario | Archivos | Commits | Unstaged | Staged | Untracked | Particularidades |
|---|---:|---:|---:|---:|---:|---|
| `small` | 100 | 1,000 | 7 | 3 | 2 | Historial lineal |
| `medium` | 5,000 | 10,000 | 200 | 70 | 30 | 20 ramas + merges |
| `large` | 25,000 | 50,000 | 800 | 300 | 100 | Escala alta sin leer todos los diffs al abrir |
| `extreme` | 200 | 500 | 10 | 5 | 200 | Archivo 10,000 líneas mod., minificado 200 KB en 1 línea, binario 4 KB, 200 untracked, 20 ramas |

---

## 2. Comandos de reproducción

```bash
DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo fmt --all -- --check
DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo check --offline --locked
DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo test --offline --locked
DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo build --release --offline --locked

# Suite histórica de continuidad (Etapas 1–3)
DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo test --release --offline --locked perf_baseline_suite -- --ignored --nocapture

# Suite completa Etapa 3 (con RSS pico del proceso en macOS)
/usr/bin/time -l env DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo test --release --offline --locked stage3_benchmark_suite -- --ignored --nocapture
```

---

## 3. Métricas medidas: antes vs. después (release)

### 3.1 Suite histórica (`perf_baseline_suite`, mediana de 5 corridas)

| Métrica | Pre-Etapa 3 (baseline) | Post-Etapa 3 | Δ |
|---|---:|---:|---:|
| `full_repo_load_median_ms` | 112.57 ms | **108.18 ms** | -4.39 ms (-3.9%) |
| `fast_repo_switch_median_ms` | 47.20 ms | **47.48 ms** | +0.28 ms (+0.6%) |
| `working_diff_parse_median_ms` | 45.99 ms | **45.88 ms** | -0.11 ms (-0.2%) |
| `search_in_diffs_median_ms` | 0.02 ms | **0.02 ms** | 0.00 ms |
| `search_in_repo_median_ms` | 14.82 ms | **14.68 ms** | -0.14 ms (-0.9%) |

### 3.2 Apertura de repositorio, memoria de diffs y parseo (`stage3_benchmark_suite`)

| Escenario | Apertura (antes) | Apertura lazy (después) | Δ Apertura | Parseo (antes) | Parseo canónico (después) | Δ Parseo | Heap diffs (antes) | Heap diffs (después) | Δ RAM diffs |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `small` | 48.16 ms | **46.05 ms** | -4.4% | 0.04 ms | **0.04 ms** | 0.0% | 23 KB | **6 KB** | **-73.9%** |
| `medium` | 431.08 ms | **75.66 ms** | **-82.4%** | 0.40 ms | **0.28 ms** | **-30.0%** | 604 KB | **158 KB** | **-73.8%** |
| `large` | 227.46 ms | **217.38 ms** | -4.4% | 1.46 ms | **1.06 ms** | **-27.4%** | 2,434 KB | **642 KB** | **-73.6%** |
| `extreme` | 147.72 ms | **65.40 ms** | **-55.7%** | 29.03 ms | **1.18 ms** | **-95.9% (24.6×)** | 13,919 KB | **2,220 KB** | **-84.0% (6.3×)** |

> **Nota sobre apertura lazy**: además de reducir el tiempo hasta mostrar la lista de archivos modificados y `--numstat`, en `medium`/`large`/`extreme` el heap inicial de diffs en memoria al abrir es **0 KB** (solo metadatos `DiffFileMeta`), cargando por lotes únicamente las tarjetas expandidas cercanas al viewport (`first_batch8`: `14.98 ms` small, `15.40 ms` medium, `18.31 ms` large, `22.88 ms` extreme).

### 3.3 Procesos Git, grafo, búsqueda y sintaxis

| Métrica | Antes | Después | Δ / Nota |
|---|---:|---:|---|
| `small` `graph_load_ms` (spawns) | 40.63 ms (3) | **29.25 ms (2)** | **-28.0%**, -1 spawn |
| `medium` `graph_load_ms` (spawns) | 67.85 ms (3) | **56.67 ms (2)** | **-16.5%**, -1 spawn |
| `large` `graph_load_ms` (spawns) | 229.67 ms (3) | **180.08 ms (2)** | **-21.6%**, -1 spawn |
| `extreme` `graph_load_ms` (spawns) | 48.03 ms (3) | **30.36 ms (2)** | **-36.8%**, -1 spawn |
| Grafo paginación incremental (`LoadMore`) | Re-ejecutaba todo (`3` spawns) | **`1` spawn** (`--skip` + cursor) | Reutiliza `GraphLayoutCursor` si `HEAD` no cambió |
| Catálogo de ramas (`list_branch_catalog`) | 4 procesos secuenciales | **3 spawns** (1 `for-each-ref` + `remote` en paralelo) | `23.02–23.68 ms` |
| `syntax_10k_rust_lines_ms` | 6.70 ms | **6.30 ms** | -6.0% + caché LRU 4 MB independiente del tema |
| `syntax_200kb_mini_ms` | 1.39 ms | **1.37 ms** | -1.4% (tope seguro 4,096 B en UI sin truncar texto) |
| Búsqueda `DiffOnly` en streaming | Requería todos los diffs en RAM | `stream_diff_search`: exact match parity (`9`, `230`, `500`, `500`) | Nunca omite diffs no cargados |
| Startup `db_open` / `settings` / `git_check` / `themes` | Doble apertura SQLite + `load_all_themes` + shortcuts | Apertura única SQLite + `load_startup_custom_theme` (0 I/O para Dark/Light/creator) + shortcuts diferidos | `0.04 / 0.00 / 12.21 / 0.22 ms` |
| Peak RSS del runner de benchmark (`/usr/bin/time -l`) | No medido | **93.7 MB** (`98,222,080` B) | `peak memory footprint`: **70.3 MB** (`73,712,216` B) incluyendo generación de 25k archivos/50k commits |

### 3.4 Comparativa de perfiles release (`Cargo.toml`)

Todos con `lto = "thin"`, `strip = true`, `codegen-units = 1`:

| `opt-level` | Tamaño binario | Tiempo build | Decisión |
|---|---:|---:|---|
| **`"s"`** | **7.8 MB** | 24.86 s (incremental) | **Seleccionado** — menor tamaño, cuello principal es Git CLI I/O |
| `2` | 8.3 MB (+0.5 MB) | 55.74 s (full) | Descartado — +6.4% tamaño sin beneficio dominante |
| `3` | 8.8 MB (+1.0 MB) | 56.61 s (full) | Descartado — +12.8% tamaño sin beneficio dominante |

---

## 4. Estrategia de carga diferida y estados

- **Separación metadatos / contenido**: `git status --porcelain=v2 --branch -uall -z` + `git diff --numstat -z` en paralelo producen `DiffFileMeta` (ruta, estado, staged/unstaged, binario, untracked, conflicto, adiciones/eliminaciones, `SyntaxLang`, líneas estimadas) sin leer cuerpos de diff ni archivos untracked al abrir.
- **Estados explícitos (`DiffLoadState`)**: `NotLoaded`, `Queued`, `Loading`, `Loaded`, `TooLarge`, `Binary`, `Empty`, `Error(String)`.
- **Estrategia híbrida**: repositorios pequeños (`<= 12` archivos) precargan el primer lote dentro del mismo worker inicial para evitar un frame extra; repositorios medianos/grandes cargan bajo demanda por lotes (máximo 32 rutas / 16 KB de args por invocación para compatibilidad Windows) cuando una tarjeta está expandida e interseca `clip_rect.expand(400.0)`.
- **Protección de archivos grandes**: diffs con más de `12,000` líneas estimadas o `> 2 MB` (archivo único) se marcan `TooLarge` y muestran botón explícito `"Cargar diff completo"`.
- **Cancelación de lotes obsoletos**: `ChangesState::diff_batch_cancel` (`CancelToken`) cancela lotes en vuelo al recargar o cambiar de repositorio, validando `(project_id, generation, ignore_whitespace)` al drenar resultados.

---

## 5. Estrategia de cachés y presupuestos de memoria

Implementación común: `ByteLruCache<K, V>` (`src/cache.rs`), 100% safe Rust, O(1) con lista doblemente enlazada por índices y presupuesto estricto por bytes (`used_bytes <= max_bytes`).

| Caché | Presupuesto | Clave | Invalidación |
|---|---:|---|---|
| Diffs cargados (`ChangesState::diff_cache`) | **32 MB** | `(project_id, generation, ignore_whitespace, is_staged, file_path)` | Limpieza conservadora en cada cambio de `diff_generation` (stage, unstage, commit, branch switch, reset, checkout, merge, rebase, stash, refresh), cambio de `-w`, o cambio de proyecto |
| Vista previa de archivos (`SearchState::preview_cache`) | **8 MB** | `(project_id, diff_generation, rel_path)` | Limpieza al recargar repositorio o cambiar de proyecto |
| Tokens de sintaxis (`src/syntax.rs`) | **4 MB** | `(SyntaxLang, LexerState, line)` | Independiente del tema; expulsión LRU estricta; líneas `> 4,096 B` omiten caché y tokenización sin truncar texto |

### Evaluación de presupuestos de caché (8 / 16 / 32 / 64 MB)

En `medium` (300 diffs = `158 KB` tras compactación canónica) y `large` (1,200 diffs = `642 KB`), los 4 presupuestos obtuvieron **100% hits, 0 misses y 0 evictions**. Gracias a la representación canónica (`arena: String` + `CanonicalLine` + `SbsRowRef`), **32 MB** permite retener decenas de miles de líneas de diff y varios archivos extremos simultáneamente sin riesgo de crecimiento ilimitado en sesiones prolongadas.

---

## 6. Optimizaciones descartadas o diferidas

- **`opt-level = 2` / `3`**: descartados (+0.5 MB / +1.0 MB sobre `"s"` sin mejoras relevantes frente al coste dominante de Git CLI).
- **Reemplazar Git CLI por `libgit2` / `gitoxide`**: fuera de alcance de Etapa 3 por restricción explícita (mantiene compatibilidad y cero dependencias nuevas). Queda documentado como propuesta futura si se requiere apertura sub-10 ms en repositorios con > 100,000 archivos.
- **Precarga especulativa agresiva de todos los diffs en background**: descartada porque satura RAM y procesos Git en repos con 1,000+ cambios; se prefirió estrategia híbrida (`<= 12` archivos) + lotes bajo demanda por viewport.
- **Truncado silencioso de líneas minificadas**: descartado; se omite inline diff y tokenización por encima de `4,096 B` preservando intacto todo el texto visible.

---

## 7. Limitaciones conocidas

- **Entorno headless**: la validación se ejecutó en macOS sin sesión gráfica interactiva; no se midieron FPS en vivo, uso de CPU en reposo en ventana GUI ni `RSS` de la app GUI abierta (solo del runner de benchmark vía `/usr/bin/time -l`, ya que `ps` está restringido dentro del sandbox).
- **Multiplataforma**: ramas `#[cfg(windows)]` y `#[cfg(target_os = "linux")]` no se compilaron localmente en macOS; la compatibilidad se mantiene por diseño (batching de args a 16 KB, `CREATE_NO_WINDOW`, sin dependencias extra).
- **Clippy preexistente**: existen errores preexistentes de `clippy` bajo `rustc 1.100.1` en archivos no modificados de la base (mismo conjunto de Etapas 1–2); se mantuvo **0 warnings** en `cargo check` y `cargo build`.

---

## 8. Recomendaciones futuras (Etapa 4)

1. Evaluar índice de búsqueda/caché opcional de metadatos del grafo por repositorio para repos con > 100k commits.
2. Medir y validar FPS, CPU en reposo y RSS en sesiones GUI reales en **Windows**, **macOS** y **Linux** (incluyendo DPI/zoom altos y `word_wrap` sobre archivos de 10k+ líneas).
3. Evaluar reducción adicional de spawns en `list_remotes` (1 proceso `remote -v` en lugar de helpers separados) y considerar benchmark comparativo futuro frente a `gitoxide` (`gix`) como backend opcional de solo lectura.

---

## 9. Etapa 3.1 — Consolidación y comparativa vs. `bca6863`

### 9.1 Comparativa de rendimiento (release, en reposo)

| Métrica | `bca6863` (Etapa 3) | Etapa 3.1 | Δ / Nota |
|---|---:|---:|---|
| `PERF_BASELINE` `full_repo_load_median_ms` | 108.18 ms | **108.10 ms** | -0.07% |
| `PERF_BASELINE` `fast_repo_switch_median_ms` | 47.48 ms | **47.15 ms** | -0.70% |
| `PERF_BASELINE` `working_diff_parse_median_ms` | 45.88 ms | **45.43 ms** | -0.98% |
| `PERF_BASELINE` `search_in_diffs_median_ms` | 0.02 ms | **0.02 ms** | 0.0% |
| `PERF_BASELINE` `search_in_repo_median_ms` | 14.68 ms | **15.06 ms** | +2.6% (streaming `sync_channel(128)` + tope 4 MB) |
| `startup_db_open / settings / git_check / themes` | 0.04 / 0.00 / 12.21 / 0.22 ms | **0.03 / 0.00 / 12.18 / 0.20 ms** | Equivalente |
| `syntax_10k_rust_lines_ms` / `syntax_200kb_mini_ms` | 6.30 / 1.37 ms | **6.24 / 1.40 ms** | Equivalente |
| `small` `lazy_open_ms` / `first_batch8_ms` | 46.05 / 14.98 ms | **47.50 / 14.75 ms** | Equivalente (5 spawns) |
| `medium` `lazy_open_ms` / `first_batch8_ms` | 75.66 / 15.40 ms | **76.29 / 14.76 ms** | Equivalente (5 spawns) |
| `large` `lazy_open_ms` / `first_batch8_ms` | 217.38 / 18.31 ms | **204.00 / 17.76 ms** | **-6.2%** apertura |
| `extreme` `lazy_open_ms` / `first_batch8_ms` | 65.40 / 22.88 ms | **56.13 / 24.10 ms** | **-14.2%** apertura |
| `diff_heap_kb` (`small` / `medium` / `large` / `extreme`) | 6 / 158 / 642 / 2,220 KB | **6 / 165 / 670 / 2,226 KB** | +`old_path: Option<String>` (soporte exacto de renombramientos) |
| `stream_diff_search_ms` (`small`..`extreme`) | 35.89 / 78.21 / 202.26 / 62.75 ms | **36.80 / 78.14 / 200.03 / 63.21 ms** | Paridad exacta (`9 / 230 / 500 / 500` hits) |
| `graph_load_ms` (`small`..`extreme`, spawns) | 29.25 / 56.67 / 180.08 / 30.36 ms (2) | **31.44 / 58.64 / 179.92 / 31.07 ms (2)** | Equivalente |
| `graph_p2_inc_spawns` | 1 | **2** | +1 spawn intencional (`show-ref --head` snapshot anti-duplicados/omisiones) |
| Runner peak RSS (`/usr/bin/time -l`) | 93.7 MB (`98,222,080` B) | **93.8 MB (`98,369,536` B)** | `peak memory footprint`: **70.4 MB** (`73,859,672` B) |
| Binario release (`opt-level = "s"`) | 7.8 MB | **7.9 MB** | +0.1 MB |
| Clippy (`--all-targets -- -D warnings`) | 49 errores | **0 errores, 0 warnings** | Resuelto en totalidad |
| Tests (`cargo test --offline --locked`) | 105 passed, 2 ignored | **118 passed, 2 ignored** | +13 regresiones obligatorias |

### 9.2 Garantías endurecidas (Etapa 3.1)

- **Streaming sin pérdida de registros**: `read_stream_line_exact` descarta únicamente el exceso hasta `\n`, preservando intacto el byte 0 de la siguiente línea. Las búsquedas procesan líneas de hasta `4 MB` (`SEARCH_MAX_STREAM_LINE_BYTES`) y archivos untracked en streaming hasta `16 MB` (`MAX_UNTRACKED_SEARCH_BYTES`), reportando `incomplete_notice` o `cancelled` explícitamente.
- **Anti-thrashing de caché**: `ByteLruCache::insert_tracked` devuelve `CacheInsertOutcome::RejectedOversize` o `evicted`; las tarjetas expulsadas pasan a `cache_evicted_keys` sin auto-encolarse hasta que el usuario pulse `"Recargar diff"`. La vista previa usa `active_preview_fallback` ante rechazo.
- **Snapshot del grafo**: `get_commit_graph_log_page` valida un hash FNV-1a 64-bit sobre `git show-ref --head` filtrado por `GraphBranchScope`. Si cambian refs entre páginas, reinicia la carga desde `skip = 0` (`invalidated_reset = true`).
- **Cancelación robusta**: `GitExecutor` aísla procesos hijos en `process_group(0)` en Unix (matando descendientes con `-KILL -<pgid>`), propaga errores de lectura de pipes (`PipeReadError`) y vigila cancelación/timeout incluso cuando `stdout` no emite bytes o el hijo tarda en salir tras EOF.

### 9.3 Medición del runner vs. aplicación GUI real

El valor **93.8 MB RSS / 70.4 MB footprint** corresponde **exclusivamente al runner de `stage3_benchmark_suite`** (que además genera fixtures con `git fast-import` de hasta 25,000 archivos y 50,000 commits dentro del mismo proceso de prueba). No representa el RSS ni la CPU en reposo de la aplicación gráfica `GitViewerRust` abierta en una sesión de escritorio, ya que el sandbox actual es headless (sin display ni acceso a `ps`).

Para medir la aplicación GUI real en una estación de trabajo:

- **macOS**: abrir `./target/release/GitViewerRust`, luego `ps -o rss,pcpu,thcount -p <PID>` en reposo y durante scroll/búsqueda, o usar Instruments (`Allocations` / `Time Profiler`).
- **Linux**: `pidstat -r -u -p <PID> 1` o `/usr/bin/time -v ./target/release/GitViewerRust`.
- **Windows**: `Get-Process GitViewerRust | Select-Object WorkingSet64,CPU,Threads` en PowerShell o Process Explorer.
