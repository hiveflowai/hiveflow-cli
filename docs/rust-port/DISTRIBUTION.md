# Distribución del binario de Rust

El binario `hiveflow` de Rust se distribuye como **un solo archivo**: no necesita
nada junto a él. Este documento explica qué se publica, cómo se hace una release,
qué hacen los instaladores, cómo se actualiza solo y qué está firmado.

## Contrato (no cambiar sin avisar a los otros repos)

| Qué | Valor |
|---|---|
| Tag | `v<versión>` = `version` de `rust/Cargo.toml` (hoy `2.0.0`) |
| Assets | `https://github.com/hiveflowai/hiveflow-cli/releases/latest/download/<asset>` y `/releases/download/v<ver>/<asset>` |
| macOS | `hiveflow-aarch64-apple-darwin.tar.gz`, `hiveflow-x86_64-apple-darwin.tar.gz` (dentro: `hiveflow`) |
| Linux (estático, musl) | `hiveflow-aarch64-unknown-linux-musl.tar.gz`, `hiveflow-x86_64-unknown-linux-musl.tar.gz` (dentro: `hiveflow`) |
| Windows | `hiveflow-x86_64-pc-windows-msvc.zip`, `hiveflow-aarch64-pc-windows-msvc.zip` (dentro: `hiveflow.exe`) |
| Checksums | `SHA256SUMS` (formato de `sha256sum`: `<hex>  <asset>`) |
| Instalación macOS/Linux | `~/.local/bin/hiveflow` (el binario real) + symlinks `hive`, `hf`, `flow` |
| Instalación Windows | `%LOCALAPPDATA%\hiveflow\bin\hiveflow.exe` + copias `hive.exe`, `hf.exe`, `flow.exe`; carpeta en el PATH del usuario |
| Config | `~/.config/hiveflow` en todos los sistemas (sin cambios) |
| Versión | `hiveflow --version` → `hiveflow <x.y.z>` (de Cargo) |

## Binario standalone: recursos embebidos

`rust/build.rs` empaqueta `lib/core`, `lib/agent` y `lib/skills` (≈900 KB, ≈250 KB
comprimidos) en un tar.gz determinista que entra al ejecutable con `include_bytes!`
(`rust/src/core/resources.rs`). `lib/engine/` y `assets/` (propietarios, fuera del
repo público) **nunca** se embeben.

`resource_root()` (en `rust/src/main.rs`) resuelve, en orden:

1. `$HIVEFLOW_ROOT` si está definida (pruebas, puente bash).
2. Una carpeta con `lib/skills` junto al ejecutable o hasta 5 niveles arriba
   (checkout: `rust/target/*/hiveflow` → raíz del repo). Por eso las suites de
   paridad y `cargo test` no cambian.
3. Los recursos embebidos, extraídos una vez a
   `~/.config/hiveflow/runtime/<versión>-<sha12>/` (con `HF_CONFIG_DIR` /
   `HIVEFLOW_CONFIG_DIR` si están). Un sello `.stamp` con el sha del paquete evita
   re-extraer; las carpetas de otras versiones se borran al extraer una nueva.

El resto del código sigue leyendo rutas (`<root>/lib/skills/builtin`, el shim de
`hiveflow swarm`), así que el binario standalone se comporta igual que un checkout.

### Lo que todavía necesita bash

- `hiveflow swarm` (y `/swarm`, `/ralph`, `/prd`, `/dashboard` en el REPL): el motor
  swarm son módulos de bash propietarios que se bajan de la cuenta
  (`GET /api/cli/engine`) y corren en un **bash 4+** aparte. Los helpers de
  `lib/core/*.sh` que carga el shim vienen embebidos. Sin bash, el error es claro
  (EN/ES): *"The swarm engine … runs on bash 4+ and no bash was found. Install bash
  (macOS: brew install bash; Windows: Git Bash or WSL) or point HIVEFLOW_BASH to it."*
  Con bash 3 (el de macOS) se mantiene el mensaje de siempre (`brew install bash`).
- Todo lo demás (REPL, agente, memoria, tickets, workers, mail, update…) es Rust puro:
  no usa `jq`, `curl` ni bash.

## Cómo sacar una release

1. En `develop`: subir `version` en `rust/Cargo.toml` (y `cargo build` para que se
   actualice `Cargo.lock`). Pasar por el flujo normal `develop → main`.
2. Crear y subir el tag sobre el commit de `main`:
   ```bash
   git tag v2.0.0 <sha-de-main>
   git push origin v2.0.0
   ```
3. `.github/workflows/rust-release.yml` corre solo:
   - `check-version`: falla si el tag no es `v` + la versión de Cargo.
   - `build` (matriz de 6): macOS arm64 y x86_64 en `macos-latest`; Linux musl
     aarch64 y x86_64 con `cargo zigbuild` en `ubuntu-latest` (estáticos, sin
     glibc); Windows x86_64 y aarch64 (cross desde x64, MSVC + clang para `ring`)
     en `windows-latest`. Prueba de humo `--version` en los que corren nativos en
     el runner (macOS arm64, Linux x86_64, Windows x86_64).
   - `release`: junta los 6 archivos, genera `SHA256SUMS` y crea la release
     (`--generate-notes`) o, si ya existe, sube los assets con `--clobber`.
4. También se puede correr a mano (Actions → rust-release → Run workflow): con
   `tag` vacío solo compila y deja los artefactos (`release-assets`) 14 días; con
   un tag existente vuelve a publicar los assets de ese tag.

`releases/latest` es la última release no marcada como prerelease: al publicar
`v2.0.0`, los instaladores y el auto-update la toman sin más cambios. Para probar
antes, marcar la release como prerelease y usar `HIVEFLOW_VERSION=2.0.0`.

## Instaladores

Viven en `installer/` y se copian a `hiveflow-web/public/` cuando se publiquen
(`install.sh`, `install.ps1`). Mientras tanto `hiveflow.ai/install.sh` sigue
instalando el CLI de bash desde npm.

### `installer/install.sh` (macOS + Linux, POSIX sh, sin jq)

```bash
curl -fsSL https://hiveflow.ai/install.sh | sh
```

1. Detecta el target: Darwin arm64/x86_64 (en un shell bajo Rosetta en Apple
   silicon elige arm64), Linux aarch64/x86_64.
2. Baja `hiveflow-<target>.tar.gz` y `SHA256SUMS` de `releases/latest/download`
   (o de `download/v<ver>` con `HIVEFLOW_VERSION`), verifica el sha256 con
   `sha256sum`, `shasum -a 256` u `openssl`.
3. Comprueba que el binario arranca (`--version`), borra los symlinks de una
   instalación vieja de bash (`~/.local/bin/{hiveflow,hive,hf,flow}` →
   `~/.hiveflow/cli/…`), copia el binario y lo renombra en su lugar (atómico) y crea
   `hive`, `hf`, `flow` como symlinks relativos. No pisa un `hf`/`hive`/`flow` que
   sea otro programa (p. ej. el CLI de HuggingFace).
4. Avisa si `~/.local/bin` no está en el PATH o si otro `hiveflow` (npm global) va
   antes.

**Fallback:** si no hay binario para la plataforma (p. ej. Linux armv7 de 32 bits),
la descarga falla o el binario no arranca, hace exactamente lo de hoy: baja el
paquete npm de `@hiveflow/cli` a `~/.hiveflow/cli` y corre su `install.sh` (bash CLI).
**Un checksum que no coincide no cae al fallback**: se detiene sin tocar nada (rc 1).

Variables: `HIVEFLOW_VERSION=x.y.z`, `HIVEFLOW_INSTALL_DIR=<dir>`,
`HIVEFLOW_RELEASES_BASE=<url>` (default `https://github.com/hiveflowai/hiveflow-cli/releases`),
`HIVEFLOW_NPM_REGISTRY=<url>` (solo para el fallback; pruebas). El fallback siempre
instala la última versión de npm en `~/.local/bin` (ignora `HIVEFLOW_VERSION` y
`HIVEFLOW_INSTALL_DIR`, como el instalador de hoy).

### `installer/install.ps1` (Windows PowerShell 5.1+ y PowerShell 7)

```powershell
irm https://hiveflow.ai/install.ps1 | iex
```

Detecta x64/ARM64, baja `hiveflow-<target>.zip` + `SHA256SUMS`, verifica con
`Get-FileHash`, extrae a `%LOCALAPPDATA%\hiveflow\bin` (un `hiveflow.exe` en uso se
renombra a `.old`), crea `hive.exe`/`hf.exe`/`flow.exe` como copias y agrega la
carpeta al PATH del usuario (`[Environment]::SetEnvironmentVariable('Path', …, 'User')`)
si falta. Mismas variables `HIVEFLOW_VERSION`, `HIVEFLOW_INSTALL_DIR`,
`HIVEFLOW_RELEASES_BASE`. No hay fallback a bash en Windows (el CLI de bash no corre
ahí): sin binario, el error sugiere WSL.

## Auto-actualización (`rust/src/core/update.rs`)

Canales (`hf_update_channel`):

| Canal | Cuándo | Qué hace |
|---|---|---|
| `git` | `HIVEFLOW_ROOT` es un clon | compara con `origin HEAD`; avisa, no instala |
| `tarball` | `HIVEFLOW_ROOT` bajo `~/.hiveflow/cli` | avisa, no instala |
| `binary` | recursos embebidos en uso y el exe no está en `node_modules` | **se actualiza solo** |
| `npm` | el resto | compara con npm; avisa, no instala |

Canal `binary`:

1. `GET https://api.github.com/repos/hiveflowai/hiveflow-cli/releases/latest`
   (`HF_RELEASES_URL` en pruebas) → `tag_name` sin la `v` → `.update.latest_version`.
2. Si es mayor que la versión actual: baja `SHA256SUMS` y el asset de la plataforma de
   `<base>/download/v<ver>/` (`HIVEFLOW_RELEASES_BASE`), verifica el sha256, saca
   `hiveflow`/`hiveflow.exe` del tar.gz/zip.
3. Lo escribe junto al ejecutable (`.hiveflow-update-<pid>`), comprueba que
   `--version` dice exactamente `hiveflow <ver>` y lo pone en su lugar:
   - unix: `rename` sobre el ejecutable real (resuelve symlinks: actualizar desde
     `hf` reemplaza `hiveflow` y el symlink sigue igual).
   - Windows: renombra el exe en uso a `hiveflow.exe.old`, mueve el nuevo a su lugar,
     recrea `hive.exe`/`hf.exe`/`flow.exe` (hardlink o copia) y borra los `.old` en el
     siguiente arranque (`startup_cleanup`).
4. Cualquier fallo (sin red, sin entrada en `SHA256SUMS`, checksum distinto, binario
   que no arranca o con otra versión, carpeta sin permisos) no toca nada.

Cuándo corre:
- `hiveflow update`: siempre (explícito), dice la versión instalada
  (`Updated to v2.0.1.`) o `You are on the latest version (v2.0.0, binary).`
- `hiveflow update check`: solo consulta y avisa.
- Al abrir el REPL (`hiveflow`) como mucho una vez por hora
  (`HIVEFLOW_AUTO_UPDATE_INTERVAL`, 3600 s) y siempre con `hiveflow remote`; si
  instala, relanza el nuevo con los mismos argumentos (`exec` en unix, proceso hijo
  en Windows).
- Comprobación en segundo plano para el aviso: una vez al día
  (`HIVEFLOW_UPDATE_INTERVAL`, 86400 s).
- Apagado: `HIVEFLOW_NO_AUTO_UPDATE=1` o `.update.auto = "false"` (instalación al
  abrir) y `HIVEFLOW_NO_UPDATE_CHECK=1` (comprobación en segundo plano).

El API de GitHub sin token permite 60 peticiones/hora por IP; con los intervalos de
arriba un usuario hace ~1/hora como mucho.

Pruebas (sin red): `rust/tests/self_update.rs` (servidor HTTP local que hace de API
y de host de descargas: check, update a través de un symlink, checksum distinto,
asset ausente, versión equivocada, ya al día, sin red, auto-update al abrir con
relanzamiento y con fallo) y unitarias en `update.rs` / `resources.rs`.

## Firma

| Plataforma | Estado |
|---|---|
| macOS | Si existen los secrets `APPLE_CERT_P12_BASE64`, `APPLE_CERT_PASSWORD` (Developer ID Application) se firma con hardened runtime y timestamp; con `APPLE_ID`, `APPLE_TEAM_ID`, `APPLE_APP_PASSWORD` además se notariza (`notarytool`, sin staple: un Mach-O suelto no se puede grapar, Gatekeeper consulta el ticket en línea). Sin secrets, el paso se salta con un aviso y el binario lleva solo la firma ad-hoc del linker. Como `curl` y la auto-actualización no ponen el atributo de cuarentena, el binario corre igual. |
| Windows | **Sin firmar** por ahora: el certificado EV está en una YubiKey y no se puede usar desde CI. Al bajarlo con `install.ps1` (`Invoke-WebRequest`) no lleva Mark-of-the-Web, así que SmartScreen no lo bloquea; bajado a mano desde el navegador sí puede avisar. Para firmar: hacerlo a mano con la YubiKey sobre los `.exe` del artefacto y volver a subir (cambia el sha → regenerar `SHA256SUMS`), o pasar a un HSM en la nube (Azure Trusted Signing). |
| Linux | Sin firma; la integridad viene de `SHA256SUMS` (servido por GitHub sobre HTTPS). |

## npm

`npm install -g @hiveflow/cli` instala el binario nativo en macOS, Linux y Windows
(mismo esquema que esbuild, Biome y el CLI de Sentry):

1. Un paquete por plataforma con solo el binario en `bin/` y `os`/`cpu` declarados:
   `@hiveflow/cli-darwin-arm64`, `-darwin-x64`, `-linux-arm64`, `-linux-x64` (musl,
   sirve en glibc), `-win32-x64`, `-win32-arm64`.
2. `@hiveflow/cli@2.x` los declara en `optionalDependencies` (npm instala solo el que
   coincide) y su `bin` (`hiveflow`, `hive`, `hf`, `flow`) es `bin/hiveflow.js`: busca
   el paquete de la plataforma, lo ejecuta con los mismos argumentos y devuelve su
   código de salida. Le pone `HIVEFLOW_ROOT` = la carpeta del paquete (si no viene
   puesto) para que los recursos salgan del mismo sitio con cualquier layout de npm.
3. Sin paquete de plataforma (plataforma sin binario o `--omit=optional`) cae a
   `bash hiveflow.sh`, que sigue dentro del paquete. Por eso `@hiveflow/cli` conserva
   `hiveflow.sh`, `install.sh` y `lib/`: el fallback de `install.sh` baja el tarball
   de npm y corre su `install.sh`. Ya no lleva `postinstall` (`chmod` rompía
   `npm install` en Windows).
4. El binario detecta que vive bajo npm (canal `npm`): no se reemplaza solo. El aviso
   y `hiveflow update` dicen `npm install -g @hiveflow/cli@latest`.

Publicar (en la Mac mini, después de `installer/sign-release.sh`, para que npm lleve
los binarios firmados):

```bash
installer/npm-publish.sh v<version> --dry-run   # arma los 7 paquetes, prueba npm install aquí
installer/npm-publish.sh v<version>             # publica: primero las plataformas, luego @hiveflow/cli
```

Baja los assets de la release, los verifica con `SHA256SUMS`, toma `hiveflow.sh` y
`lib/` del tag y `bin/hiveflow.js` de la copia local. Necesita una sesión de npm con
escritura en `@hiveflow` (`~/.npmrc`, cuenta `hiveflow_team`); el token no se guarda
en GitHub, así que no se publica desde CI. Si una versión ya está en npm, la salta.

## Qué no está probado todavía

- El workflow `rust-release.yml` no ha corrido en GitHub (validado con `actionlint`);
  en particular el cross de `aarch64-pc-windows-msvc` (necesita el clang del runner
  para `ring`) y la firma/notarización (sin secrets en el repo).
- El código `#[cfg(windows)]` de la auto-actualización (rename a `.old`, alias,
  `startup_cleanup`) solo se compiló aislado para `x86_64/aarch64-pc-windows-msvc`;
  no ha corrido en Windows.
- `install.ps1` se probó con PowerShell 7.7 en macOS contra un servidor local (descarga,
  checksum, extracción, copias, PATH, checksum distinto); no en Windows real ni en
  Windows PowerShell 5.1.
- `install.sh` se probó en macOS arm64 (zsh → `/bin/sh`), no en Linux/dash/busybox.

## Signing (after every release)

The CI has no signing keys, so `rust-release.yml` publishes unsigned binaries. After the
release is published, run on the Mac mini (Developer ID certificate + YubiKey):

```bash
installer/sign-release.sh v<version>            # signs Windows (YubiKey) + macOS (Developer ID, notarized), re-uploads
installer/sign-release.sh v<version> --dry-run  # same, without uploading
```

It regenerates `SHA256SUMS`, so the installers and `hiveflow update` keep verifying.
