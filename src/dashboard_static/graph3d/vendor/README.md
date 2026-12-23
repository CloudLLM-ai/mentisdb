# Vendored three.js

The 3D memory view of the dashboard embeds these files in the binary, so the
dashboard never fetches code from the network.

- Project: three.js r185 (npm `three` 0.185.0), MIT, see `LICENSE`
- Source: https://registry.npmjs.org/three/-/three-0.185.0.tgz
- Tarball sha256: `5f52a93ffb7d5bd87735d414fad83709af45ddcb77f8c1198dda98971074433d`
- Files: `package/build/three.module.min.js` and `package/build/three.core.min.js`,
  unmodified, compressed with `gzip -9n`

r185 is the last release that ships minified builds; later ones only have the
unminified files. No addon is used: camera, bloom and shaders are our own.

| File | sha256 (uncompressed, as released) | sha256 (.gz, as embedded) |
|---|---|---|
| `three.module.min.js` | `86bcee248b64f44bcfc23c331ae74619061957d59cab040171dcb6fb5900beb6` | `d5e6f7e562a4b29381c0f7aa5825845c7f9cf57176a06be56dfd73432daee276` |
| `three.core.min.js` | `0e9dd2793e01d0d9eb4f2ab00b4ffcdd4488275ebebee5c31fa8d347bc29f0bf` | `de1625af050770e4757cca7a8f24f8b04e0ef3a47c4ee28c97962b863b0176e4` |

Check a file with `gzip -dc three.core.min.js.gz | shasum -a 256`. To update:
download the npm tarball, compare its integrity with the npm registry, compress
the two files, and refresh this table (`tests/dashboard_graph_tests.rs` compares
the hashes).
