## [1.5.1](https://github.com/snomiao/Comfy-AI/compare/v1.5.0...v1.5.1) (2026-12-25)

### Bug Fixes

* updates go by your own settings, not those of the directory comfy-ai runs in ([#10](https://github.com/snomiao/Comfy-AI/issues/10)) ([1bdbf0d](https://github.com/snomiao/Comfy-AI/commit/1bdbf0d000da77b6329823ee2c03d29da7ec1d76))

## [1.5.0](https://github.com/snomiao/Comfy-AI/compare/v1.4.0...v1.5.0) (2026-12-13)

### Features

* **rs:** --help, --version, usage errors, tail and attach answered natively ([#8](https://github.com/snomiao/Comfy-AI/issues/8)) ([0820c16](https://github.com/snomiao/Comfy-AI/commit/0820c160849fda2a547826f0172b40e3a057cede))

## [1.4.0](https://github.com/snomiao/Comfy-AI/compare/v1.3.0...v1.4.0) (2026-12-11)

### Features

* say which comfy-ai the daemon and each tab run, and which to update ([80f1e77](https://github.com/snomiao/Comfy-AI/commit/80f1e77683f3a7daed022cd41b61e3ab544ac104))

### Bug Fixes

* send the daemon's hello only in answer to a tab hello that names its version ([68a2ca9](https://github.com/snomiao/Comfy-AI/commit/68a2ca907f1807096784c84599982e9d2224506e))
* take the updates template v3 ([c977112](https://github.com/snomiao/Comfy-AI/commit/c977112a84fbd86907c06b8422fa06821f6977ba))
* take the updates template v4 ([7b53624](https://github.com/snomiao/Comfy-AI/commit/7b536241c1fbfa30593a33486c2fa9554ae9bd6d))

## [1.3.0](https://github.com/snomiao/Comfy-AI/compare/v1.2.4...v1.3.0) (2026-12-11)

### Features

* say when a newer comfy-ai is out, and `comfy-ai upgrade` to install it ([89ed307](https://github.com/snomiao/Comfy-AI/commit/89ed307c0d1a25822b6b1d2415313ae71e0eb623))

## [1.2.4](https://github.com/snomiao/Comfy-AI/compare/v1.2.3...v1.2.4) (2026-12-10)

### Bug Fixes

* comfy-ai on a machine with node and no bun ([a05ac67](https://github.com/snomiao/Comfy-AI/commit/a05ac676a901dba7f715393d93e9438ecb95d089))

## [1.2.3](https://github.com/snomiao/Comfy-AI/compare/v1.2.2...v1.2.3) (2026-12-05)

### Performance Improvements

* comfy-ai is a native binary when installed from npm ([#3](https://github.com/snomiao/Comfy-AI/issues/3)) ([b46bc62](https://github.com/snomiao/Comfy-AI/commit/b46bc62168b4dfa54c335563c1428bf51a5c2a29))

## [1.2.2](https://github.com/snomiao/Comfy-AI/compare/v1.2.1...v1.2.2) (2026-04-29)

### Bug Fixes

* use dist/cli.js as bin entry for npm publish ([012d445](https://github.com/snomiao/Comfy-AI/commit/012d445bb34b2410fcff068640f8e31e63d96993))

## [1.2.1](https://github.com/snomiao/Comfy-AI/compare/v1.2.0...v1.2.1) (2026-04-29)

### Bug Fixes

* restore full CLI implementation lost during rebase conflict resolution ([bc24d41](https://github.com/snomiao/Comfy-AI/commit/bc24d41df8f578a8a85222b9452ae26838528010))

## [1.2.0](https://github.com/snomiao/Comfy-AI/compare/v1.1.0...v1.2.0) (2026-04-29)

### Features

* WS-localhost bridge daemon + typed CLI protocol ([72d2268](https://github.com/snomiao/Comfy-AI/commit/72d2268923a65c95d9dbb44e4dcf577b4d84a8cd))

## [1.1.0](https://github.com/snomiao/Comfy-AI/compare/v1.0.1...v1.1.0) (2026-04-28)

### Features

* show help on fail in CLI ([e95bef5](https://github.com/snomiao/Comfy-AI/commit/e95bef5a0463748b6169c750fe65566abf246e7b))

## [1.0.1](https://github.com/snomiao/Comfy-AI/compare/v1.0.0...v1.0.1) (2026-04-28)

## 1.0.0 (2026-04-28)

### Features

* add yargs CLI and semantic-release pipeline ([c2bbd24](https://github.com/snomiao/Comfy-AI/commit/c2bbd242493b5740d48e47152d6fff804db7992d))

### Bug Fixes

* disable npm provenance for private repo, add chmod to bin build ([fd31f17](https://github.com/snomiao/Comfy-AI/commit/fd31f1716955f93d584ea11c3cd0c669d3f1503c))
* use NODE_AUTH_TOKEN secret directly, remove broken OIDC exchange step ([b677817](https://github.com/snomiao/Comfy-AI/commit/b67781742cbd5623332a31a5bc9d83ea3d4e20fb))

## 1.0.0 (2026-04-28)

### Features

* add yargs CLI and semantic-release pipeline ([c2bbd24](https://github.com/snomiao/Comfy-AI/commit/c2bbd242493b5740d48e47152d6fff804db7992d))

### Bug Fixes

* disable npm provenance for private repo, add chmod to bin build ([fd31f17](https://github.com/snomiao/Comfy-AI/commit/fd31f1716955f93d584ea11c3cd0c669d3f1503c))

## 1.0.0 (2026-04-28)

### Features

* add yargs CLI and semantic-release pipeline ([c2bbd24](https://github.com/snomiao/Comfy-AI/commit/c2bbd242493b5740d48e47152d6fff804db7992d))
