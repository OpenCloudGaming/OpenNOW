# Contributing to OpenNOW (volturine fork)

Thanks for contributing. This is a fork of
[OpenCloudGaming/OpenNOW](https://github.com/OpenCloudGaming/OpenNOW); see the
[README](../README.md) for what it adds.

## Project Layout

- Desktop application: `opennow-qt/` (Qt 6, C++20 and QML)
- Application services: `native/opennow-core/` (Rust)
- In-process streaming runtime: `native/opennow-streamer/` (Rust)
- Localization: `locales/` (edit only `en.json`; the other locale files are maintained translations)

## Translations

Join the [OpenNOW Discord](https://discord.gg/8EJYaJcNfD) and open a ticket asking for
Crowdin access. Include the language you want to translate. If you already have a
reviewed batch of changes, mention it in the ticket.

Submit translations in Crowdin. Its sync regenerates the non-English files in
`locales/`, so direct pull requests for those files can be overwritten. For changes
to English source strings, edit `locales/en.json` and run `npm run locales:check`.

## Local Setup

Install Qt 6.8+ with Quick, Multimedia and ShaderTools, CMake 3.24+, a C++20
toolchain, SDL3, Cargo and the platform media dependencies. See
[`opennow-qt/README.md`](../opennow-qt/README.md) for runtime and smoke-test guidance.

```bash
git clone https://github.com/volturine/OpenNOW.git
cd OpenNOW
cmake -S opennow-qt -B build/opennow-qt -DCMAKE_BUILD_TYPE=Debug
cmake --build build/opennow-qt
```

## Build and Checks

```bash
ctest --test-dir build/opennow-qt --output-on-failure
cargo test --manifest-path native/opennow-core/Cargo.toml
cargo test --manifest-path native/opennow-streamer/Cargo.toml --workspace
```

Node.js 22.22+ is needed only for repository localization validation, not to build or
run the desktop application. No npm dependency installation is required:

```bash
npm run locales:check
```

For local packaging after configuring and building the desired release configuration:

```bash
cmake --build build/opennow-qt --config Release --target package
```

CI builds the Qt/native stack in `qt-ci.yml`. Releases are published by pushing a `vX.Y.Z` tag,
which runs `qt-release.yml`; see [`docs/qt-release.md`](../docs/qt-release.md).

## Pull Requests

1. Create a feature branch from `main`
2. Keep commits focused and clear
3. Run the affected Qt/Rust tests and relevant formatting/lint checks; follow `AGENTS.md`
4. Open a PR against `main` in [volturine/OpenNOW](https://github.com/volturine/OpenNOW) with a concise summary

Changes that are not specific to this fork are often better sent to
[OpenCloudGaming/OpenNOW](https://github.com/OpenCloudGaming/OpenNOW) first; the fork merges
upstream regularly.

Attach one-off verification screenshots and recordings to the PR instead of committing
them. Keep images in the repository only when documentation or the application uses them.
