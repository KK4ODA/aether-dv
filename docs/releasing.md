# Releasing Aether DV

A release is a `vX.Y.Z` tag on `main`. The `package` workflow then:
1. builds the app with the engine bundled, on Linux, macOS (Apple silicon) and Windows;
2. signs the update packages;
3. publishes the installers to the public [KK4ODA/aether-dv-releases](https://github.com/KK4ODA/aether-dv-releases);
4. points the update feed there.

Installed copies find the update when they next check. They install it only when the operator clicks **Install and restart**.

## How updates are trusted

- Every update package is signed with the project's update key. The app carries the matching public key and refuses anything else.
- The signature also names the version it was signed for, and the app rejects a package whose signed version differs from the one the feed announces. A tampered feed therefore can't push an older release.
- The feed is `latest.json` on the `main` branch of the releases repo, at `https://raw.githubusercontent.com/KK4ODA/aether-dv-releases/main/latest.json`. Pre-releases are listed too, which `releases/latest` would hide.
- **Whoever holds the private key can ship code to every installation.** Keep it offline, back it up, and never commit it.
- **If the key is lost**, installed apps can no longer be updated. Each operator would have to reinstall a build carrying a new public key by hand.

## One-time setup

1. **Releases repo.** On GitHub, create the public repository `KK4ODA/aether-dv-releases` and tick **Add a README** (the feed is committed to its `main` branch).
2. **Update key.** On your own computer, with either Node.js or Rust installed. Choose a password when asked. The command writes `aether-dv.key` (private) and `aether-dv.key.pub` (public). Back up both, with the password, somewhere offline.

   **Windows (PowerShell), with Node.js.** No Rust needed. If `node --version` fails, run `winget install OpenJS.NodeJS.LTS` and reopen PowerShell.
   ```powershell
   mkdir $HOME\.tauri -Force
   ```
   ```powershell
   npx.cmd @tauri-apps/cli signer generate -w $HOME\.tauri\aether-dv.key
   ```
   - Use `npx.cmd`, not `npx`. On Windows' default settings, PowerShell refuses to run `npx.ps1` ("running scripts is disabled").
   - Use `$HOME`, not `~`. PowerShell doesn't always expand `~` for other programs.

   To copy a key file into a GitHub secret or variable without retyping it (repeat with `aether-dv.key.pub` for the variable):
   ```powershell
   Get-Content $HOME\.tauri\aether-dv.key -Raw | Set-Clipboard
   ```

   **Linux or macOS, with Rust:**
   ```bash
   cargo install tauri-cli --version "^2" --locked
   ```
   ```bash
   cargo tauri signer generate -w ~/.tauri/aether-dv.key
   ```
   With Node.js instead of Rust, the generate command is `npx @tauri-apps/cli signer generate -w ~/.tauri/aether-dv.key`.
3. **Token for publishing.** The releases repo must exist first, because the token page only lists existing repositories. Open https://github.com/settings/personal-access-tokens/new (or GitHub → Settings → Developer settings → Fine-grained tokens → Generate new token). Copy the token as soon as it's shown; GitHub shows it only once.
   - **Resource owner:** KK4ODA
   - **Repository access:** only `aether-dv-releases`
   - **Permissions:** Contents set to Read and write
   - **Expiry:** a date you'll remember to renew
4. **Secrets and variables.** In `KK4ODA/aether-dv` → Settings → Secrets and variables → Actions:

   | Kind | Name | Value |
   |---|---|---|
   | Secret | `TAURI_SIGNING_PRIVATE_KEY` | the full contents of `aether-dv.key` |
   | Secret | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | its password |
   | Secret | `RELEASES_TOKEN` | the token from step 3 |
   | Variable | `UPDATER_PUBKEY` | the full contents of `aether-dv.key.pub` |

   A tag build fails with a clear message if any of these is missing. It never publishes an unsigned release.

## Each release

1. Set the version in `Cargo.toml` (`[workspace.package] version`) and `app/src-tauri/tauri.conf.json` (`version`). The workflow refuses a tag that doesn't match.
2. Write `docs/releases/vX.Y.Z.md`. It becomes both the release page and the text shown in the app's update prompt.
   Then read `app/ui/manual.md` against the changes in this release, correct it, and set its line `This manual describes Aether DV X.Y.Z.` to the new version. CI (`app/tools/check_manual.py`) fails until the version line matches the app.
3. Merge to `main`, then tag and push:
   ```bash
   git tag vX.Y.Z
   ```
   ```bash
   git push origin vX.Y.Z
   ```
   Without git, create the tag on GitHub instead:
   - Open https://github.com/KK4ODA/aether-dv/releases/new, then **Choose a tag** → type `vX.Y.Z` → **Create new tag on publish**.
   - Set the target to `main` and tick **Set as a pre-release**, then **Publish release**.

   This also leaves an empty release entry in the private repo. You can delete it afterwards; the tag stays.
4. Watch the `package` workflow. When it's green, the release is on the releases repo and the feed points at it.

Versions `0.x` and versions with a suffix (`1.0.0-rc.1`) are published as GitHub pre-releases.

## Testing the updater

`app/tools/updater-e2e.sh WORKDIR` runs the whole path on Linux with a throwaway key:
1. builds the current version and the next patch version as AppImages;
2. serves the feed locally;
3. runs the older build under Xvfb.

That build must find the update, verify it, install it over itself and restart as the new version. It uses the test-only `selftest` feature, which is never enabled in release builds.

## What the updater does not do

- **Linux:** the AppImage updates itself. Installs from the `.deb` or `.rpm` are updated through the same packages, which needs administrator rights (the updater asks via the system's password prompt).
- **The engine:** it is bundled, so an update replaces it too. An engine started by the app is stopped during the update, and you start it again from the connect screen. An engine you started yourself from the installation folder must be stopped before installing; on Windows the installer can't replace a running program.
- **OS code signing:** installers are not code-signed for Windows or notarised for macOS yet (Phase F). Windows SmartScreen and macOS Gatekeeper warn on first install. On macOS the app is ad-hoc signed (`bundle.macOS.signingIdentity` `"-"` in `tauri.conf.json`), so Gatekeeper offers **Open Anyway** under System Settings, Privacy & Security; with no signature (0.3.27 and earlier) it called the app "damaged", and only `xattr -dr com.apple.quarantine` got past it. On macOS 26.6.1 (Tahoe, M1), 0.3.28 still showed no window after Open Anyway for one tester, and the same `xattr` line fixed it (2026-12-16), so the manual gives it for every version. Right-click, Open no longer works from macOS 15 on. The update-signature check above is separate from OS code signing and is always enforced.
