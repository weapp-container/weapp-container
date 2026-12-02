# Public SDK Release Status

[简体中文](public-sdk-release.md) · **English**

Checked on 2026-12-02. Native SDKs, DevTools, and the core runtime still have no stable product release. `@weapp-container` toolchain packages published the same day have non-prerelease npm `latest` versions. Those versions are toolchain releases. Stable product releases of DevTools, the native SDKs, and the core runtime are still unpublished. Source availability, anonymous registry downloads, successful builds, and device acceptance are separate states.

GitHub `runtime-v0.1.0-preview.7.1` and `devtools-v0.1.0-preview.7.4` are still prereleases. The dist-tags for `@weapp-container/sdk-contract` and `@weapp-container/react-native` match the 2026-11-27 record. Maven Central, pub.dev, CocoaPods, and the iOS / Desktop archive URLs were not requested again; those rows below remain the 2026-11-27 observations.

| SDK / artifact | `0.1.0-preview.7.1` status | Current limitation |
| --- | --- | --- |
| Core runtime | GitHub prerelease `runtime-v0.1.0-preview.7.1` is anonymously downloadable | Prerelease only |
| DevTools | GitHub prerelease `devtools-v0.1.0-preview.7.4` is anonymously downloadable | macOS provides arm64 and x86_64 DMGs; macOS and Windows packages are unsigned; prerelease only |
| Android | Maven Central coordinate `io.github.weapp-container:weapp-container-android:0.1.0-preview.7.1` resolves | Prerelease only |
| Contract | npm `@weapp-container/sdk-contract@0.1.0-preview.7.1` installs, and its `preview` dist-tag points to that version | `latest` still points to historical `0.1.0-preview.7.0`, which is not stable |
| React Native | npm package `@weapp-container/react-native@0.1.0-preview.7.1` installs, its `preview` dist-tag points to that version, and its Android dependency resolves | `latest` also points to a prerelease; the pinned iOS native archive URL is unavailable |
| Flutter | All seven hosted `.7.1` packages are published on pub.dev | Native builds still require platform-specific verification |
| iOS | The core prerelease contains an iOS SDK tarball | The pinned SwiftPM and CocoaPods archive URLs in `sdk-ios` return 404; its GitHub release does not exist |
| Desktop | The core prerelease contains macOS, Linux, and Windows SDK tarballs | The standalone `sdk-desktop` GitHub release does not exist; the macOS archive URL in the public CocoaPods Specs returns 404 |

The available prerelease installation entries are:

```kotlin
implementation("io.github.weapp-container:weapp-container-android:0.1.0-preview.7.1")
```

```sh
npm install @weapp-container/react-native@0.1.0-preview.7.1
```

```sh
npm install @weapp-container/sdk-contract@0.1.0-preview.7.1
```

```yaml
dependencies:
  weapp_container: 0.1.0-preview.7.1
```

On 2026-11-27, Android, Flutter, Contract, and React Native package versions were checked through anonymous Maven Central, pub.dev, and npm metadata requests. The Contract and React Native npm dist-tags were checked again on 2026-12-02 and are unchanged. Contract's `preview` dist-tag points to `0.1.0-preview.7.1`, while `latest` still retains historical `0.1.0-preview.7.0`. React Native's `latest` and `preview` tags both point to prerelease `0.1.0-preview.7.1`. Consumers should use exact versions or the `preview` tag until a stable native release exists. The iOS and Desktop GitHub releases, CocoaPods Specs, and pinned archive URLs remain the 2026-11-27 observations and were not requested again. No `WeappContainer` or `WeappContainerDesktop` entry was found on CocoaPods Trunk at that time.

## Toolchain npm packages

On 2026-12-02 the following npm `latest` dist-tags were checked through anonymous registry metadata. The versions published at 2026-12-01 21:09–21:10 UTC (2026-12-02 05:09–05:10 Asia/Hong Kong) are:

| Package | `latest` |
| --- | --- |
| `@weapp-container/container-manifest` | `0.2.0` |
| `@weapp-container/node` | `0.2.0` |
| `@weapp-container/agent` | `0.1.1` |
| `@weapp-container/vite` | `0.1.1` |
| `@weapp-container/vitest` | `0.1.1` |
| `@weapp-container/runtime-darwin-arm64` | `0.1.1` |
| `@weapp-container/runtime-darwin-x64` | `0.1.1` |
| `@weapp-container/runtime-linux-arm64` | `0.1.1` |
| `@weapp-container/runtime-linux-arm64-musl` | `0.1.1` |
| `@weapp-container/runtime-linux-x64` | `0.1.1` |
| `@weapp-container/runtime-linux-x64-musl` | `0.1.1` |
| `@weapp-container/runtime-win32-arm64` | `0.1.1` |
| `@weapp-container/runtime-win32-x64` | `0.1.1` |

`@weapp-container/plugin-contract@0.1.0` was published earlier, at 2026-12-01 13:11 UTC. Its `latest` and `preview` dist-tags both point at `0.1.0`. `@weapp-container/agent@0.1.1` depends on `@weapp-container/container-manifest@0.2.0`. For the packages in the table, the `preview` dist-tag is still `0.1.0`.

These GitHub Releases are not prereleases and have no installer assets. They serve the Node toolchain and QuickJS test subprocesses. Stable product releases of the native SDKs, DevTools, and the core runtime still follow the requirements at the end of this document.

## Unsigned DevTools prerelease installation

The current `devtools-v0.1.0-preview.7.4` macOS and Windows installers are not platform-signed, so the first launch may show an operating-system warning. Choose the macOS DMG that matches the processor architecture, either arm64 or x86_64. Download only from the matching GitHub Release and compare the downloaded file's SHA-256 with the `SHA256SUMS` entry published there before removing its download marker.

Maintainers can run `pnpm devtools:loop:smoke` to exercise the local Web Player launcher, project preflight, first-screen rendering and interaction, in-place WXSS reload, JS restart, failed-build retention and recovery with the repository's minimal project. Pass `--project <dir>` to preflight, launch and inspect the first screen of another supported project. The JSON report defaults to `~/.codex/private-validation/weapp-container/devtools-loop/report.json`. This check uses the locally built simulator and headless Chromium. It does not establish conformance for official WeChat DevTools, GPU rendering, emulators or physical devices.

On macOS, open the `.dmg`, drag `Weapp Container DevTools.app` to Applications, then run:

```sh
shasum -a 256 "$HOME/Downloads/weapp-container-devtools-macos-arm64.dmg"
xattr -dr com.apple.quarantine "/Applications/Weapp Container DevTools.app"
open "/Applications/Weapp Container DevTools.app"
```

The website marks the matching DMG when the browser exposes a reliable architecture hint. Safari and browsers without a reliable hint show both options for manual selection. Portable `.tar.gz` and `.zip` archives remain in the GitHub Release, while the website download page exposes only directly installable DMG, DEB, and MSI packages.

`xattr` removes only this app's quarantine metadata. It does not create a signature or notarization. Replace the path when the app is installed elsewhere. Do not disable Gatekeeper globally.

For the Windows MSI, verify the hash, remove that file's Zone Identifier, and start it from PowerShell:

```powershell
Get-FileHash "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi" -Algorithm SHA256
Unblock-File -Path "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi"
Start-Process "$env:USERPROFILE\Downloads\weapp-container-devtools-windows-x86_64.msi"
```

For a ZIP package, run `Unblock-File` on the ZIP before extracting it. If SmartScreen still appears, choose **More info** > **Run anyway** only after verifying the release source and hash. `Unblock-File` removes only the downloaded file's Zone Identifier. It does not create an Authenticode signature. Do not disable Defender or SmartScreen globally. Platform-signed stable packages, with notarization on macOS, should not require these manual steps.

## Example Applications

Each SDK example uses a portable fixture with a matching runtime version. Review the platform requirements and release limitations in its SDK README, then follow the example directory's commands to create the fixture, build the application, and launch a device or simulator.

- [Android reference app](../sdk/android/consumer/README.en.md)
- [iOS UIKit consumer](../sdk/ios/examples/consumer/README.en.md)
- [React Native consumer](../sdk/react-native/example/README.en.md)
- [Flutter consumer](../sdk/flutter/example/README.en.md)
- [Desktop consumer](../sdk/desktop/consumer/README.en.md)
- [Contract C ABI host consumer](../sdk/contract/examples/consumer/README.en.md)

## Release Channels

The native runtime publisher selects a channel from the semantic version. `X.Y.Z` may create a GitHub stable release and mark it Latest. A version with a prerelease identifier creates a GitHub prerelease and is not marked Latest. npm `latest` and `preview` dist-tags, and Maven Central, CocoaPods, and pub.dev, continue to publish immutable version numbers.

repoctl creates a GitHub Release for each published npm package. A non-prerelease toolchain tag must not occupy the repository Latest release. The `Keep GitHub Latest on product releases` workflow runs after a release is published and can also be run manually. It moves Latest off those tags. The only tags allowed to remain Latest are stable `devtools-vX.Y.Z` and `runtime-vX.Y.Z` tags.

The signed DevTools stable update manifest is published as `updates.json` on the fixed `devtools-stable` release:

```text
https://github.com/weapp-container/weapp-container/releases/download/devtools-stable/updates.json
```

Clients use that address. They do not use `/releases/latest/download/updates.json`. On 2026-12-02 the repository Latest release was `@weapp-container/container-manifest@0.2.0` (prerelease false, no assets). `/releases/latest/download/updates.json` followed that tag and returned 404. Preview tags do not sign or publish this manifest. A stable tag still fails before publishing when the macOS signing and notarization material, Windows Authenticode material, or update key is missing.

The public install coordinates for the native SDKs, DevTools, and the core runtime remain the prereleases in the table above.

## Maintainer Credentials

Use this table to determine where each credential comes from. Apple and Windows certificates are issued by external providers. Maven Central and CocoaPods require account registration or token generation. Maintainers generate GPG and DevTools update keys locally. npm and pub.dev use GitHub OIDC and need no long-lived publication token.

| Credential | How to obtain it | Purpose |
| --- | --- | --- |
| Apple Developer ID `.p12` | An organization administrator enrolls in the Apple Developer Program, creates a Developer ID Application certificate in Certificates, Identifiers & Profiles, then exports the certificate and private key from Keychain Access | macOS DevTools code signing |
| App Store Connect `.p8` | Create a Team API key under Users and Access > Integrations in App Store Connect. Record the Key ID and Issuer ID when downloading it | macOS DevTools notarization |
| Windows Authenticode `.pfx` | Request an organization code-signing certificate from a trusted CA. Confirm that its private key can be exported as PFX before ordering | Windows DevTools signing |
| Maven Central User Token | Sign in to Central Portal, verify the `io.github.weapp-container` namespace, then generate a User Token in account settings | Android SDK publication |
| CocoaPods Trunk token | Run `pod trunk register` and verify the email. CocoaPods stores the credential in `~/.netrc` | iOS and Desktop Pod publication |
| OpenPGP signing key | Run `gpg --full-generate-key` locally and publish the public key to a public keyserver | Maven Central artifact signing |
| GitHub fine-grained token | Create one only when downloading a frozen historical private runtime archive, with Contents: read access to that archive repository | Local historical archive download |
| npm / pub.dev publication access | Configure a GitHub trusted publisher on each npm or pub.dev package | Automated publication with short-lived OIDC authorization |
| DevTools update signing key | Generate an Ed25519 key pair locally and keep an encrypted backup | Signing the update manifest |

Distribute private keys, export passwords, and tokens through a password manager and GitHub Secrets. Do not paste them into issues, pull requests, logs, or chat.

### macOS DevTools signing and notarization

Have an organization administrator enroll in the [Apple Developer Program](https://developer.apple.com/programs/enroll/). Organization enrollment usually requires legal-entity details, a D-U-N-S number, and a person authorized to accept agreements for the organization. After joining the team, create a **Developer ID Application** certificate in **Certificates, Identifiers & Profiles**. Create its CSR in Keychain Access, download and install the certificate on the signing Mac, then export the certificate and matching private key from Keychain Access as a password-protected `.p12`. Set `WEAPP_DEVTOOLS_MACOS_SIGNING_IDENTITY` to the full identity printed by `security find-identity -v -p codesigning`.

Ask an App Store Connect administrator to open **Users and Access > Integrations > App Store Connect API**, create a **Team API key**, download its `.p8`, and record the Key ID and Issuer ID. Apple only makes the `.p8` available once, so create an encrypted backup immediately. This key authenticates notarization and is separate from the Developer ID certificate.

### Windows DevTools signing

Obtain an organization Authenticode code-signing certificate from a CA trusted by Windows. Submit the organization records, contact verification, and CSR required by the CA. Certificate products store private keys in different ways, so confirm in writing before ordering that the private key can be exported in a `.pfx`. The current workflow imports that PFX on an ephemeral Windows runner. A certificate usable only through a hardware token or cloud-signing service cannot be used by the current workflow directly. Export the PFX after issuance and store its password separately.

### SDK registry credentials

Prepare credentials in the order used by the release pipeline:

1. **Publish Android first**: an organization administrator verifies the `io.github.weapp-container` namespace in Central Portal and generates a User Token. The maintainer generates a GPG key locally and publishes its public key. Store the token username and password as `MAVEN_CENTRAL_USERNAME` and `MAVEN_CENTRAL_PASSWORD` in `sdk-android`, the ASCII-armored private key as `WEAPP_SIGNING_KEY`, and `WEAPP_SIGNING_PASSWORD` when the key is protected by a passphrase.
2. **Publish the iOS and Desktop Pods next**: the account owner runs `pod trunk register`, completes email verification, and reads the `password` field for `trunk.cocoapods.org` from `~/.netrc`. Store that Trunk token separately as `COCOAPODS_TRUNK_TOKEN` in `sdk-ios` and `sdk-desktop`.
3. **Publish Contract and React Native npm packages**: for each new package, a maintainer with npm publish access signs in and completes 2FA, then runs `npm publish --access public --tag preview`. After the package exists, bind the exact GitHub repository and workflow in npm package settings. Later releases use OIDC and need no long-lived npm token.
4. **Publish Flutter packages on pub.dev**: the owner manually publishes each package once. In pub.dev Automated publishing, bind `weapp-container/sdk-flutter`, the release workflow, and the package name. Later releases use GitHub OIDC and do not store a pub.dev token.
5. **Sign DevTools**: Apple Developer ID, the App Store Connect API key, and the Windows Authenticode certificate must be issued by the relevant organization account or certificate authority. They serve macOS signing, notarization, and Windows signing respectively, and cannot be replaced by the GPG or DevTools update keys.

- **Maven Central (`sdk-android`)**: Verify the `io.github.weapp-container` namespace in Central Portal, then generate a **User Token** from account settings. Set its username and password as `MAVEN_CENTRAL_USERNAME` and `MAVEN_CENTRAL_PASSWORD`. These are CI credentials, not the Portal login password. Generate an OpenPGP key with GnuPG that supports detached signing, publish its public key to a public keyserver, and set the ASCII-armored private key as `WEAPP_SIGNING_KEY`. Set `WEAPP_SIGNING_PASSWORD` when that private key has a passphrase. The Android workflow reads these Actions secrets in the `sdk-android` repository.
- **Historical private runtime archives**: `WEAPP_CONTAINER_RUNTIME_TOKEN` is required only when a manifest selects a frozen historical version. Ask a repository maintainer to grant access to `weapp-container/runtime-artifacts-private-archive`, then create a fine-grained GitHub token with **Contents: read** access to that repository and inject it through the environment. The current preview.7.1 and source-build paths do not require this token.
- **CocoaPods (`sdk-ios`, `sdk-desktop`)**: Install CocoaPods and run `pod trunk register maintainer@example.com "Maintainer Name"`, then follow the verification email. Trunk stores its account token in the `trunk.cocoapods.org` entry in `~/.netrc`. Set that token as the `COCOAPODS_TRUNK_TOKEN` secret in both repositories. The account that publishes a Pod becomes its owner and manages later maintainers.
- **npm (`sdk-contract`, `sdk-react-native`)**: The publisher needs permission for the relevant `@weapp-container` package. A maintainer manually publishes a new package after logging into npm and completing 2FA. Once the package exists, configure a trusted publisher in its npm settings for the exact GitHub repository and `publish-npm.yml` workflow. The workflows use OIDC, so later releases need no long-lived npm token.
- **pub.dev (`sdk-flutter`)**: The publisher needs release access to all seven packages. Configure a GitHub trusted publisher on each existing package's pub.dev admin page, targeting `weapp-container/sdk-flutter`. The publication workflow uses OIDC and needs no pub.dev token in GitHub. A new package still needs an owner to make its first manual publication before setting up its trusted publisher.

To create the Maven signing key, generate it locally and export it to a protected directory outside the repository, then publish its public key to a public keyserver:

```sh
gpg --full-generate-key
gpg --list-secret-keys --keyid-format LONG
umask 077
gpg --armor --export-secret-keys YOUR_KEY_ID > /secure/path/weapp-signing-private.asc
gpg --armor --export YOUR_KEY_ID > /secure/path/weapp-signing-public.asc
gpg --keyserver hkps://keys.openpgp.org --send-keys YOUR_KEY_ID
```

Replace `YOUR_KEY_ID` with the generated key ID and `/secure/path` with a directory readable only by the maintainer. Store the private file contents as the `WEAPP_SIGNING_KEY` secret.

### DevTools update key

The DevTools update manifest uses an Ed25519 key pair generated by the maintainer. No certificate authority issues it. Run this Node.js 24 command from a protected directory outside the repository:

```sh
node --input-type=module <<'NODE'
import { generateKeyPairSync } from 'node:crypto';
import { writeFileSync } from 'node:fs';

const { privateKey, publicKey } = generateKeyPairSync('ed25519');
writeFileSync('weapp-devtools-update-private.pem', privateKey.export({ type: 'pkcs8', format: 'pem' }), { mode: 0o600 });
writeFileSync('weapp-devtools-update-public.pem', publicKey.export({ type: 'spki', format: 'pem' }));
NODE
```

Keep an encrypted backup and use the same key pair throughout the stable update lifecycle. Set the private PEM as the core repository secret `WEAPP_DEVTOOLS_UPDATE_PRIVATE_KEY` and the public PEM as the repository variable `WEAPP_DEVTOOLS_UPDATE_PUBLIC_KEY`. New DevTools clients embed that public key to verify updates. Losing the private key prevents future updates from being trusted by already released clients.

### GitHub configuration

Add secrets under each repository's **Settings > Secrets and variables > Actions**. Add the public update key as a repository variable. Set the Base64 contents of `.p12`, `.p8`, and `.pfx` as `WEAPP_DEVTOOLS_MACOS_CERTIFICATE_BASE64`, `WEAPP_DEVTOOLS_MACOS_NOTARY_KEY_BASE64`, and `WEAPP_DEVTOOLS_WINDOWS_SIGNING_CERTIFICATE_BASE64`, respectively. Put the certificate export passwords in their matching `*_PASSWORD` secrets, the Mac identity in `WEAPP_DEVTOOLS_MACOS_SIGNING_IDENTITY`, and the API Key ID and Issuer ID in their matching secrets. Generate a separate strong password for `WEAPP_DEVTOOLS_MACOS_KEYCHAIN_PASSWORD` and keep it in a password manager. Encode files as single-line Base64 values. The workflow restores them on ephemeral runners. Never commit certificates, `.netrc`, GPG private keys, or key files.

As of 2026-11-27, GitHub secret-name queries show that the core repository still lacks the DevTools secrets `WEAPP_DEVTOOLS_MACOS_CERTIFICATE_BASE64`, `WEAPP_DEVTOOLS_MACOS_CERTIFICATE_PASSWORD`, `WEAPP_DEVTOOLS_MACOS_KEYCHAIN_PASSWORD`, `WEAPP_DEVTOOLS_MACOS_SIGNING_IDENTITY`, `WEAPP_DEVTOOLS_MACOS_NOTARY_KEY_BASE64`, `WEAPP_DEVTOOLS_MACOS_NOTARY_KEY_ID`, `WEAPP_DEVTOOLS_MACOS_NOTARY_ISSUER`, `WEAPP_DEVTOOLS_WINDOWS_SIGNING_CERTIFICATE_BASE64`, and `WEAPP_DEVTOOLS_WINDOWS_SIGNING_CERTIFICATE_PASSWORD`. The DevTools update private-key secret and public-key variable names are present. The `sdk-android` repository lists Maven username, password, and GPG signing-key secret names. Neither `sdk-ios` nor `sdk-desktop` lists `COCOAPODS_TRUNK_TOKEN`. These queries confirm secret names only. They do not verify the values, usability, or permissions. npm and pub.dev workflows use GitHub OIDC and need no long-lived publication token.

GitHub CLI can write a secret from a protected local file without putting its value in command arguments or terminal output. Sign in as a GitHub account with repository administration access and set `SECURE_DIR` to a directory readable only by the maintainer, then run the commands for the relevant repository:

```sh
base64 < "$SECURE_DIR/developer-id.p12" | tr -d '\n' | gh secret set WEAPP_DEVTOOLS_MACOS_CERTIFICATE_BASE64 --repo weapp-container/weapp-container
base64 < "$SECURE_DIR/notary-api-key.p8" | tr -d '\n' | gh secret set WEAPP_DEVTOOLS_MACOS_NOTARY_KEY_BASE64 --repo weapp-container/weapp-container
base64 < "$SECURE_DIR/windows-authenticode.pfx" | tr -d '\n' | gh secret set WEAPP_DEVTOOLS_WINDOWS_SIGNING_CERTIFICATE_BASE64 --repo weapp-container/weapp-container
gh secret set WEAPP_SIGNING_KEY --repo weapp-container/sdk-android < "$SECURE_DIR/weapp-signing-private.asc"
```

Enter certificate passwords, Key ID, Issuer ID, signing identity, Trunk token, and GPG passphrase in the GitHub repository settings UI. The macOS and Windows DevTools signing fields belong in the core repository. Maven Central fields belong in `sdk-android`. Set the CocoaPods token separately in `sdk-ios` and `sdk-desktop`. Each secret must be configured in the repository whose release workflow reads it.

Application guides: [Apple Developer ID certificates](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/), [App Store Connect API keys](https://developer.apple.com/help/app-store-connect/manage-keys/create-api-keys-for-app-store-connect-api/), [Sonatype Central user tokens](https://central.sonatype.org/publish/generate-portal-token/), [GnuPG key management](https://www.gnupg.org/documentation/manuals/gnupg/OpenPGP-Key-Management.html), [npm trusted publishers](https://docs.npmjs.com/trusted-publishers), [pub.dev automated publishing](https://dart.dev/tools/pub/automated-publishing), [CocoaPods Trunk setup](https://guides.cocoapods.org/making/getting-setup-with-trunk.html), and [GitHub Actions secrets](https://docs.github.com/en/actions/security-for-github-actions/security-guides/using-secrets-for-github-actions).

## Stable Release Requirements

A stable product release needs a distinct stable version, immutable installation archives for each SDK, anonymous installation-consumer verification, and target-platform build records for each package manager. `.7.1` is a prerelease and cannot be recorded as stable. Non-prerelease toolchain npm versions do not meet these requirements. The iOS and Desktop GitHub archives are unpublished, so SPM, CocoaPods, and React Native iOS paths that reference those archives cannot be reported as available.
