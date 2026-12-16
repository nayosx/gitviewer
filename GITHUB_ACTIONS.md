# Guía de GitHub Actions (Builds y Releases Multiplataforma)

Notas para configurar y mantener la compilación automática de `GitViewerRust` para **macOS (Apple Silicon M1–M4)**, **Linux (x86_64)** y **Windows (x86_64 GNU)** usando [`.github/workflows/release.yml`](.github/workflows/release.yml).

---

## 1. Qué incluye el workflow actual

El archivo `.github/workflows/release.yml` define **3 jobs** paralelos en runners nativos (sin cross-compilación complicada):

| Job | Runner | Qué hace | Artefacto generado |
|---|---|---|---|
| `build-macos-arm64` | `macos-latest` (Apple Silicon) | `cargo test` + `bash scripts/package_macos.sh aarch64-apple-darwin` | `GitViewerRust-macos-arm64.zip` (contiene `GitViewerRust.app`) |
| `build-linux-x64` | `ubuntu-latest` | Instala libs X11/Wayland, `cargo test`, `cargo build --release` | `GitViewerRust-linux-x86_64.tar.gz` |
| `build-windows-x64` | `windows-latest` | `cargo test` + `cargo build --release` (`x86_64-pc-windows-gnu`) | `GitViewerRust.exe` |

### Disparadores configurados (`on:`)
- **`workflow_dispatch`**: ejecución manual desde la pestaña **Actions** en GitHub cuando quieras generar instaladores de prueba.
- **`push: tags: ['v*']`**: ejecución automática cada vez que subas un tag de versión (ej. `v1.14.12`).

---

## 2. Cómo activarlo y usarlo en GitHub en el futuro

1. **Subir el repositorio a GitHub** asegurándote de incluir:
   - `.github/workflows/release.yml`
   - `scripts/package_macos.sh`
   - `Cargo.toml`, `Cargo.lock`, `build.rs`, `.cargo/config.toml`, `assets/`, `src/`
2. **Permisos de Actions en GitHub**:
   - Ve a **Settings → Actions → General** en tu repositorio.
   - Verifica que Actions esté habilitado (**Allow all actions and reusable workflows**).
   - Si más adelante agregas creación automática de Releases (ver sección 4), en **Workflow permissions** selecciona **Read and write permissions**.
3. **Ejecución manual de prueba**:
   - Entra a la pestaña **Actions** → selecciona **Release Multiplataforma** → clic en **Run workflow**.
   - Al terminar, descarga los 3 binarios desde la sección **Artifacts** al fondo del run.
4. **Ejecución por tag**:
   ```bash
   git tag v1.15.0
   git push origin v1.15.0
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

## 4. Mejora futura: publicar Release automático en GitHub

Ahora mismo el workflow sube **Artifacts** (descargables por usuarios logueados en GitHub, con expiración de 90 días). Si quieres que al hacer push de un tag `v*` cree automáticamente una página en **Releases** con los 3 archivos adjuntos para descarga directa:

1. Activa **Read and write permissions** en **Settings → Actions → General → Workflow permissions**.
2. Agrega este job al final de `.github/workflows/release.yml`:

```yaml
  publish-release:
    if: startsWith(github.ref, 'refs/tags/v')
    needs: [build-macos-arm64, build-linux-x64, build-windows-x64]
    runs-on: ubuntu-latest
    permissions:
      contents: write
    steps:
      - uses: actions/download-artifact@v8
        with:
          path: artifacts
      - uses: softprops/action-gh-release@v2
        with:
          files: |
            artifacts/GitViewerRust-macos-arm64/GitViewerRust-macos-arm64.zip
            artifacts/GitViewerRust-linux-x64/GitViewerRust-linux-x86_64.tar.gz
            artifacts/GitViewerRust-windows-x64/GitViewerRust.exe
```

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

Cuando subas de versión, actualiza el número en estos 4 lugares antes de hacer `git tag`:
1. `Cargo.toml` (`version = "..."`)
2. `src/main.rs` (`APP_VERSION`)
3. `build.rs` (`FILEVERSION` / `PRODUCTVERSION` / `FileVersion` / `ProductVersion`)
4. `scripts/package_macos.sh` (`VERSION`)
