# AGENTS.md

Guía de contexto rápido para agentes de IA que trabajen en `git_diff_ui`.

## 1. Propósito y arquitectura

Aplicación de escritorio en **Rust** (`edition = "2024"`) que funciona como **visor y gestor local de cambios Git**:

- [src/main.rs](src/main.rs): UI principal en `eframe`/`egui` (`0.31`), estado de la app, barra lateral de proyectos, visor de cambios locales, panel derecho de preparados/commit, modales de historial/detalle/rollback/stash y manejo de sesión.
- [src/db.rs](src/db.rs): capa de persistencia en SQLite (`rusqlite 0.44` con `bundled`). Administra las tablas `settings` y `projects`, normalización de rutas en Windows y migración única desde el antiguo `config.txt`.
- [src/git.rs](src/git.rs): ejecución de comandos `git` locales (lectura, `add`, `restore --staged`/`rm --cached`, `commit`, `log` paginado, `diff-tree`/`show`, `reset`, `revert` y `stash`, sin mostrar ventana de consola en Windows vía `CREATE_NO_WINDOW`), validación de repositorios, diálogos nativos con `rfd 0.18` y lanzamiento seguro del editor externo configurado.
- [src/diff_parser.rs](src/diff_parser.rs): parser de diffs unificados a filas side-by-side con resaltado inline por tokens y soporte de archivos untracked.
- [src/diff_view.rs](src/diff_view.rs): renderizado virtualizado de tarjetas de diff por archivo (`Agregar`/`Quitar`, `Carpeta` y `Copiar ruta`).
- [src/icons.rs](src/icons.rs): constantes de iconografía y registro de la fuente embebida [assets/codicon.ttf](assets/codicon.ttf) (`@vscode/codicons`, ~149 KB, sin dependencias externas).

## 2. Toolchain y compiladores

- **Target**: `x86_64-pc-windows-gnu` (`rustc 1.100.1` / `cargo 1.100.1`).
- **Compilador C**: MinGW-W64 `gcc` (`16.2.0`), utilizado también por `libsqlite3-sys` (`bundled`) para compilar `sqlite3.c` estáticamente dentro del binario.
- **Configuración de Cargo**: [.cargo/config.toml](.cargo/config.toml) define los `rustflags` para enlazar estáticamente `libgcc`, `libstdc++` y `winpthread`:
  ```toml
  [target.x86_64-pc-windows-gnu]
  rustflags = ["-C", "link-args=-static-libgcc -static-libstdc++ -Wl,-Bstatic -lwinpthread -Wl,-Bdynamic"]
  ```
- **Regla importante**: nunca colocar `[source.*]` ni `[target.*]` dentro de `Cargo.toml` (pertenecen a `.cargo/config.toml`; en `Cargo.toml` generan warnings).

## 3. Dependencias y modo offline

- **Dependencias principales**: `eframe = "0.31"`, `rusqlite = { version = "0.44", default-features = false, features = ["bundled"] }`, `rfd = { version = "0.18", default-features = false }`.
- **Estado de red y caché**: aunque el flujo habitual del entorno es offline, `crates.io` sí es accesible en este equipo. Al agregar `rusqlite` y `rfd`, Cargo los descargó y guardó en su caché local (`%USERPROFILE%\.cargo\registry`), por lo que los builds posteriores funcionan offline con `--offline`.
- **Carpeta `vendor/`**: pertenece a una configuración previa (solo contiene los crates anteriores a `rusqlite`/`rfd`) y **no está activa** porque `.cargo/config.toml` no define `replace-with = "vendored-sources"`. Si se necesita portabilidad 100% offline hacia otra máquina sin caché de Cargo, ejecutar `cargo vendor` para actualizar `vendor/` y añadir `[source.crates-io] replace-with = "vendored-sources"` en `.cargo/config.toml`.

## 4. Convenciones clave del proyecto

- **Base de datos SQLite**: se guarda en `%APPDATA%\git_diff_ui\git_diff_ui.sqlite` (tablas `settings` y `projects`).
- **Gestión de proyectos 1 a 1**: el usuario agrega repositorios uno por uno (`+ Agregar proyecto`) con alias, etiqueta y color identificativo. No existe escaneo automático de carpetas ni modos paralelos.
- **Sesión**: `remember_session` (activo por defecto) guarda `last_opened_project_id` al abrir un proyecto y al cerrar la ventana (`on_exit`), restaurando el último proyecto al iniciar si aún existe en disco.
- **Editor externo**: configurable desde `Configuración` (`Ninguno`, `VS Code`, `Cursor`, `Zed`, `Sublime Text`, `Personalizado`). Por defecto es `Ninguno` (sin botón); cuando está configurado aparece **un único botón en la topbar** del proyecto activo.
- **Operaciones Git locales seguras**: soporta staging por archivo (`git add`), unstage (`git restore --staged` / `git rm --cached` en HEAD inicial), `git commit` local, historial paginado (`log_page_size`), detalle/diff de commits, `revert` seguro y `rollback` (`git reset` `--soft`/`--mixed`/`--hard` con respaldo automático en `git stash` y gestión para reaplicarlos). No implementar operaciones remotas (`push`, `pull`, `fetch`, etc.) ni pasar argumentos de shell concatenados al abrir editores.

## 5. Comandos de verificación

```powershell
cargo test
cargo build
cargo build --release
# En entorno sin red (usando caché local):
cargo test --offline
cargo build --release --offline
```

El ejecutable optimizado se genera en `target/release/GitViewerRust.exe`.
