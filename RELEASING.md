# Qenlo 1.0 release checklist

Qenlo 1.0 distributes official binaries. The public repository is for viewing.
Only authorized maintainers and build services may build the engine.
Keep the license with every package. Never commit generated native libraries,
credentials, or customer agreements.

1. Verify the release version with `python scripts/check_release_versions.py sdk-v1.0.0`.
   Run the checks in AGENTS.md, SDK conformance, and the release workflow on
   the candidate branch. Inspect the package contents. Verify that the Swift
   package tests the bundled XCFramework and that Go links its bundled libraries.
2. Check for existing registry versions and Git tags. After checks pass on the
   approved commit, create the signed immutable `sdk-v1.0.0` tag. The release
   workflow builds the artifacts, SHA256SUMS and the GitHub release.
3. Verify the downloaded hashes and run consumer tests on Linux, Windows and
   macOS. Use an empty project to insert a three-dimensional record, retrieve
   it with a filter, inspect the execution report and close the handle.
4. Dispatch Publish SDKs against that tag for PyPI and npm. Confirm publisher
   access for `qenlo` and `@a3ro.dev/qenlo`. Maven Central additionally needs
   the dev.qenlo namespace and configured signing and publisher credentials.
   Check actual registry availability before announcing each package. No
   engine source packages are published for this release.

Public downloads do not grant commercial use. Commercial customers must
sign the [order](COMMERCIAL-ORDER.md) before deployment. Store signed copies
privately with the relevant version and artifact hash.
