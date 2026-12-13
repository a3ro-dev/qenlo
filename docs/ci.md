# CI and release map

Qenlo uses seven GitHub Actions workflows. A passing build does not mean packages were published to public registries.

| Workflow | Trigger | Purpose | Publishes externally |
| --- | --- | --- | --- |
| `portable correctness` | Every push and pull request | Lints and tests the Rust workspace on Linux x86-64, Linux ARM64, macOS ARM64 and Windows x86-64; reruns core tests with AVX-512 off, at the production chunk size and on 32-bit ARMv7 under qemu; builds the C ABI with the Android NDK (arm64-v8a, armeabi-v7a, x86_64) and Xcode (iOS device and simulator); lints for i686, RISC-V and wasm32 (core only); checks Windows ARM64 and research evidence | No |
| `SDK conformance` | SDK, FFI, core, lockfile, or workflow changes; manual dispatch | Tests the native ABI and the Python, TypeScript, Go and Kotlin SDKs on Linux, then the Python and TypeScript suites on Linux ARM64, macOS and Windows. The Swift package is not run in CI | No |
| `SDK release artifacts` | `sdk-v*` tag or manual dispatch | Builds the native library and a smoke-tested wheel for Linux x86-64 and ARM64 (glibc 2.28, via cargo-zigbuild), macOS ARM64 and x86-64, and Windows x86-64 and ARM64; packs npm, Go, Kotlin and the XCFramework with every platform; writes checksums | GitHub Release only on a tag |
| `Publish SDKs` | Manual dispatch with an existing SDK tag | Verifies version alignment, then publishes independent registry jobs | crates.io, PyPI, npm; Maven only when credentials exist |
| `browser & desktop ci/cd` | Browser-related changes, `v*` tags, or manual dispatch | Tests the browser and builds CLI browser binaries and Tauri compilation checks | No release job currently exists |
| `device lab packages` | `lab-v*` tag or manual dispatch | Builds desktop, Android, Apple, and telemetry lab packages | GitHub Release only on a lab tag |
| `Deploy Static Landing to GitHub Pages` | Landing, docs, or asset changes on `main`; manual dispatch | Deploys the static repository site | GitHub Pages |

## SDK release sequence

1. Merge and verify `portable correctness` and `SDK conformance`.
2. Create an immutable `sdk-vX.Y.Z` tag with matching manifest versions.
3. Wait for `SDK release artifacts` to produce the GitHub Release and checksums.
4. Manually dispatch `Publish SDKs` with that exact tag.
5. Check each registry independently. A passing workflow can still contain deliberate skips, such as Maven Central when credentials are absent.

The publication workflow runs separately because published package versions cannot be replaced or deleted. Re-running it is only partly idempotent: PyPI uses `skip-existing`, while `cargo publish` and `npm publish` fail on a version that already exists. Maven Central is skipped with a visible warning when its credentials are absent; when they exist, the job fails unless every platform's native library is in the GitHub Release.

## Platform support

| Platform | Built | Tested in CI | Shipped |
| --- | --- | --- | --- |
| Linux x86-64 (glibc 2.28+) | yes | yes | crate, wheel, npm, Go, JAR |
| Linux ARM64 (glibc 2.28+) | yes | yes, on a real ARM runner | crate, wheel, npm, Go, JAR |
| macOS ARM64 | yes | yes | crate, wheel, npm, Go, JAR, XCFramework |
| macOS x86-64 | yes | release smoke test only | crate, wheel, npm, Go, JAR, XCFramework |
| Windows x86-64 | yes | yes | crate, wheel, npm, Go, JAR |
| Windows ARM64 | yes | release smoke test only | crate, wheel, npm, Go, JAR |
| Android arm64-v8a, armeabi-v7a, x86_64 | yes (NDK) | core tests on ARMv7 under qemu; no device in CI | crate only; the device-lab APK is separate |
| iOS device and simulator | yes (Xcode) | no device in CI | XCFramework |
| i686, RISC-V 64 | lint only | no | crate only |
| WebAssembly (wasm32) | `qenlo-core` only | no | `qenlo-core` crate; the durable `qenlo` crate needs a filesystem and blocking locks |

Speed has only been measured on x86-64 (see the results docs). On every platform, results match that machine's FP64-accumulated reference distance. The kernels add in different orders, so two rows tied to the last bit can come back in either order on different CPUs.

## Tag families

- `sdk-v*` tags trigger SDK artifact builds and releases.
- `lab-v*` tags trigger device lab package builds.
- `v*` tags are reserved for the browser workflow, which does not currently publish a GitHub Release.

## Required release configuration

The `package-registries` GitHub environment protects the release jobs. You must configure the following secrets in repository settings:

- `CARGO_REGISTRY_TOKEN`
- `PYPI_API_TOKEN` (or configured PyPI trusted publishing)
- `NPM_TOKEN` (or configured npm trusted publishing)
- `MAVEN_CENTRAL_USERNAME`
- `MAVEN_CENTRAL_PASSWORD`
- `MAVEN_SIGNING_KEY`
- `MAVEN_SIGNING_PASSWORD`

Never record secret values in logs, build artifacts, documentation, or release notes.
