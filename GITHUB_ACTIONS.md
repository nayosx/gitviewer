# Guía de GitHub Actions (Builds y Releases Multiplataforma)

Notas para configurar y mantener la compilación automática de `GitViewerRust` para **macOS (Apple Silicon M1–M4)**, **Linux (x86_64)** y **Windows (x86_64 GNU)** usando [`.github/workflows/release.yml`](.github/workflows/release.yml).

---

## 1. Qué incluye el workflow actual

El archivo `.github/workflows/release.yml` define **5 jobs** (validación previa, **3 compilaciones paralelas** en runners nativos y publicación automática del Release):

| Job | Runner | Qué hace | Artefacto / resultado |
|---|---|---|---|
| `validate-tag` | `ubuntu-latest` | Valida que `refs/tags/*` cumpla formato SemVer (`vMAJOR.MINOR.PATCH[-prerelease][+build]`; se omite en `workflow_dispatch`) | Gate previo a las compilaciones |
| `build-macos-arm64` | `macos-latest` (Apple Silicon) | `cargo test` + `bash scripts/package_macos.sh aarch64-apple-darwin` | `GitViewerRust-macos-arm64.zip` (contiene `GitViewerRust.app`) |
| `build-linux-x64` | `ubuntu-latest` | Instala libs X11/Wayland, `cargo test`, `cargo build --release` | `GitViewerRust-linux-x86_64.tar.gz` |
| `build-windows-x64` | `windows-latest` | `cargo test` + `cargo build --release` (`x86_64-pc-windows-gnu`) | `GitViewerRust.exe` |
| `publish-release` | `ubuntu-latest` | Descarga los 3 artefactos y ejecuta `gh release create` (solo en tags `v*`) | GitHub Release publicado |

### Disparadores configurados (`on:`)
- **`workflow_dispatch`**: ejecución manual desde la pestaña **Actions** en GitHub cuando quieras generar compilados de prueba (sube Artifacts sin publicar Release).
- **`push: tags: ['v*']`**: ejecución automática cada vez que subas un tag de versión válido (ej. `v1.16.14-release`).

---

## 2. Cómo activarlo y usarlo en GitHub en el futuro

1. **Subir el repositorio a GitHub** asegurándote de incluir:
   - `.github/workflows/release.yml`
   - `scripts/package_macos.sh`
   - `Cargo.toml`, `Cargo.lock`, `build.rs`, `.cargo/config.toml`, `assets/`, `src/`
2. **Permisos de Actions en GitHub**:
   - Ve a **Settings → Actions → General** en tu repositorio.
   - Verifica que Actions esté habilitado (**Allow all actions and reusable workflows**).
   - El workflow ya declara `permissions: contents: write` para publicar Releases automáticamente con `gh release create`; verifica en **Settings → Actions → General → Workflow permissions** que no esté restringido a solo lectura.
3. **Ejecución manual de prueba**:
   - Entra a la pestaña **Actions** → selecciona **Release Multiplataforma** → clic en **Run workflow**.
   - Al terminar, descarga los 3 binarios desde la sección **Artifacts** al fondo del run.
4. **Ejecución por tag**:
   ```bash
   git tag v1.16.14-release
   git push origin v1.16.14-release
   ```

---

## 3. Costos y consumo de minutos en GitHub

- **Repositorio público:** todos los runners estándar (incluidos `macos-latest`, `ubuntu-latest` y `windows-latest`) son **gratuitos e ilimitados**.
- **Repositorio privado:** GitHub Free incluye **2,000 minutos/mes** gratuitos. Toma en cuenta los multiplicadores de facturación:
  - Linux (`ubuntu-latest`): **1×**
  - Windows (`windows-latest`): **2×**
  - macOS (`macos-latest`): **10×** (un build de 4 minutos consume ~40 minutos de tu cuota mensual).
- El workflow ya incluye **`Swatinem/rust-cache@v2`** para cachear `target/` y `~/.cargo`, reduciendo bastante los tiempos a partir de la segunda ejecución.

---

## 4. Publicación automática en GitHub Releases

El job `publish-release` ya está integrado en `.github/workflows/release.yml`: cuando se dispara por un tag `refs/tags/v*` y pasan `validate-tag` más las 3 compilaciones, descarga los 3 artefactos (`GitViewerRust-macos-arm64.zip`, `GitViewerRust-linux-x86_64.tar.gz` y `GitViewerRust.exe`) y crea automáticamente el Release en GitHub con `gh release create --verify-tag --generate-notes`. En ejecuciones manuales (`workflow_dispatch`) solo quedan disponibles como **Artifacts**.

---

## 5. Mejora futura (opcional): firma y notarización en macOS sin avisos

Actualmente `scripts/package_macos.sh` usa firma *ad-hoc* (`codesign --force --deep --sign -`), que es gratuita pero muestra aviso de Gatekeeper en otros Mac.

Si en el futuro contratas una cuenta **Apple Developer ($99 USD/año)** y quieres distribución sin avisos:
1. Exporta tu certificado **Developer ID Application** en `.p12`.
2. Configura estos **Repository Secrets** en GitHub (**Settings → Secrets and variables → Actions**):
   - `APPLE_CERTIFICATE_BASE64` (`.p12` codificado en Base64)
   - `APPLE_CERTIFICATE_PASSWORD`
   - `APPLE_SIGNING_IDENTITY` (ej. `Developer ID Application: Tu Nombre (TEAMID)`)
   - `APPLE_ID` / `APPLE_TEAM_ID` / `APPLE_APP_PASSWORD` (para `xcrun notarytool submit --wait`)
3. En el job `build-macos-arm64`, importa el `.p12` en un keychain temporal antes de correr `codesign --options runtime` y luego notariza el `.zip` con `xcrun notarytool` + `xcrun stapler staple GitViewerRust.app`.

---

## 6. Checklist rápido antes de crear un tag de release

Cuando subas de versión, actualiza el número en estos 3 lugares antes de hacer `git tag` (`scripts/package_macos.sh` lee la versión automáticamente desde `Cargo.toml`):
1. `Cargo.toml` (`version = "..."`)
2. `src/main.rs` (`APP_VERSION`)
3. `build.rs` (`FILEVERSION` / `PRODUCTVERSION` / `FileVersion` / `ProductVersion`)
