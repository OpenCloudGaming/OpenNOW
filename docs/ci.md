# Qt/native CI

This fork's CI runs in GitHub Actions on [volturine/OpenNOW](https://github.com/volturine/OpenNOW)
on standard GitHub-hosted runners, which are free for public repositories, except for the macOS checks and the
macOS and iOS packages, which use [virtual Macs on the fork owner's Mac](mac-runner.md). `main` is the only long-lived branch.

## Triggers

`qt-ci` runs on pull requests targeting `main`, pushes to `main`, and manual dispatches.
Feature-branch pushes do not start a second copy of the pull-request matrix. Open a PR or
dispatch the workflow to validate a feature branch. Superseded push/PR runs are cancelled;
manual runs remain independent. `qt-ci` never publishes a release.

Releases come from `qt-release`, which runs when a `vX.Y.Z` tag is pushed; see
[`qt-release.md`](qt-release.md).

The release build (`qt-release-candidate.yml`, called by `qt-release`) builds Windows x64, macOS ARM64,
and the Linux x64 AppImage. Manual package builds also cover Linux ARM64, DEB, and Flatpak. There are no
Windows ARM64 or Intel Mac packages.

## Merging into main

Tests run on pull requests: the shared checks, Windows x64, macOS ARM64, and Linux x64, all at the same time. The platform
checks are skipped when only `docs/`, `ios/`, or Markdown files in the repository root changed. CI does not run
the iOS app's tests.

`main` is protected, also for administrators. It accepts only commits for which the
**Pull request checks** job passed, on a branch that is up to date with `main`. What gets merged is therefore
exactly what was tested, and neither `main` nor a release tests it again. When `main` moves on, choose
**Update branch** on the pull request; its checks then run again. Direct pushes to `main` are refused,
so upstream merges need a pull request too.

A push to `main` compiles the Windows and Linux code without running tests, because pull requests and
releases can read only the caches that `main` saved. The Mac jobs keep their own on the Mac.

## Runners

| Work | Runner |
| --- | --- |
| Shared checks, Linux x64 checks and packages | `ubuntu-24.04` |
| Linux ARM64 packages | `ubuntu-24.04-arm` |
| Windows x64 checks and packages | `windows-2022` |
| Unsigned macOS test packages | `macos-15` |
| Release macOS packages, iOS TestFlight builds | `opennow-mac`, a new [virtual Mac](mac-runner.md) per job |
| macOS checks | `opennow-mac-checks`, a new [virtual Mac](mac-runner.md) per job |
| Update-signing jobs | `ubuntu-24.04`, separate job, no workspace cache |

Pin the Ubuntu version: the signing jobs require Python 3.11 or newer and OpenSSL 3. Windows
stays on `windows-2022` because it carries Visual Studio 2022, the compiler the Qt
`msvc2022` packages are built for; `windows-2025` moves to newer Visual Studio releases.

GitHub's machines are small (4 vCPUs, 3 on macOS), so a run with empty caches takes noticeably
longer, especially on Windows. GitHub sometimes has no free macOS ARM64 machine and
cancels the job after about 15 minutes without starting it ("not acquired by Runner"). That is
not a build failure: rerun the failed jobs.

Windows desktop-application tests are not run by GitHub Actions. Windows x64 checks run
Cargo tests, `ctest -L ci-unit`, and the signed update-helper integration.

Every job except the opt-in macOS and Windows Qt SDK qualifications, which set their own version, uses the same fixed
Rust version, because a new Rust release can add lints that fail the
checks. To update, change `dtolnay/rust-toolchain@<version>` everywhere under `.github` in one pull
request and fix what the new version reports. The first run after that builds without a Rust cache.

Build jobs check out the workflow's immutable `github.sha`, not an independently supplied
ref, so a dispatch input cannot select code that writes into the caller's cache scope.

## Caches

No cache is required for correctness: misses rebuild from source, and the test,
packaging, smoke, and signing steps are unchanged.

- **Qt SDK:** `install-qt-action` caches the downloaded SDK.
- **Rust:** `.github/actions/rust-build-cache` saves complete Cargo target directories,
  including vendored native libraries, build-script outputs, and Cargo fingerprints, as
  `actions/cache` archives. Keys separate operating systems, architectures, caller
  namespaces, Rust and native toolchains, ABI settings, and the committed vendor tree,
  then the lockfiles and source commit, with compatible fallbacks. Cargo still checks
  source changes, features, profiles, and dependency versions; a cache hit is not
  permission to skip a build or a test. The cache does not include Cargo credentials,
  configuration, installed tools, or release signing material.
- **Qt C++:** `ccache-action` persists a compressed compiler cache, capped at 1 GB per
  platform/architecture. CMake uses `ccache` as its compiler launcher, including Windows
  Ninja Multi-Config builds.
- **Flatpak:** deliberately uncached. The SDK and build state are several GB and would push the
  Rust and compiler caches out of GitHub's 10 GB repository limit.
- **SDL3:** `actions/cache` persists only the Release installation. Keys include the SDL
  release, host and target architecture, compiler/CMake identity, macOS deployment target,
  and recipe hash. There is deliberately no partial-key restore for this prebuilt dependency.

The virtual Macs use none of these caches. They keep the Qt SDK, SDL3, Rust, and the Cargo targets on two disks,
one for releases and one for pull requests; see [`mac-runner.md`](mac-runner.md).

Manual package jobs and Linux and Windows release builds share one cache namespace per platform;
`opennow-qt/tests/test_ci_workflow.py` pins that alignment. A release runs on a tag and can read only
what `main` saved, so every push to `main` also compiles the Windows and Linux releases (the `release-cache` and
`checks-linux` jobs in `qt-ci`) and saves them. All compiler and dependency
caches distinguish the target architecture, including cross-builds on the same host.

Rust caches are written only by push or manual runs on `main` that have the triggering
commit checked out. Pull requests and manual runs on other branches only restore. GitHub
scopes caches by branch, so feature branches can read `main`'s caches but not the reverse.
GitHub keeps 10 GB of caches per repository and evicts the least recently used; Rust
targets for several operating systems and architectures compete for that space, so expect
an occasional cold build.

## Native checks

Qt and native dependencies are installed before Cargo compilation. The native check
runner uses independent core, streamer, and Qt lanes with a bounded CPU budget and
separate logs. The core tests are the exception: a core test thread uses about half
a CPU core, so that lane runs two threads per core of its share. Core tests finish before
the signed-helper integration test cleans and rebuilds their shared target. That integration test keeps its single-threaded execution
and ephemeral signing key.

Each Qt build directory has one CTest scheduler. Full package performance acceptance does
not overlap external Rust workloads.

## Manual build experiments

The manual `qt-ci` workflow builds unsigned test packages kept as workflow artifacts for 14 days; they
are never published.

The same workflow accepts `linux_arm64_host=x64` to benchmark an additional ARM64 Linux
release and all Qt test executables cross-built on the x64 runner, alongside the native
ARM64 baseline. The default is `native`. A separate Ubuntu 24.04 ARM64 development sysroot
is downloaded and extracted without installing ARM programs on the host. The ARM runner
then restores the build/test tree without rebuilding, verifies its revision, version,
paths, file hashes, ELF architecture and CTest inventory, and runs the complete CTest,
AppImage, bundled-DEB and smoke checks. No tests run under emulation. Flatpak is not
cross-compiled. Run it with `linux_arm64_host=x64`.

## Measuring changes

The first run after a compiler, cache-key, or recipe change can be cold. Use two
consecutive runs on the same commit to tell a cold cache from a warm one, and a
subsequent source edit to check incremental invalidation. Changes to vendored sources
must rebuild the affected native library.

The `native-check-diagnostics-*` artifacts contain separate lane logs, elapsed times,
the Qt JUnit report, and Cargo timing reports from test compilation. Compare those phase
times, the CCache Statistics job summaries, cache restore/save logs and total job time,
including cache transfer, before claiming a speedup. A workflow's creation time and its
first job's start time show queueing delays, which are separate from build performance.

Local checks for the cache and release trust contracts:

```sh
python3 -m unittest discover -s opennow-qt/tests -p test_ci_build_cache.py
python3 -m unittest discover -s opennow-qt/tests -p test_ci_release_trust.py
actionlint .github/workflows/qt-ci.yml .github/workflows/qt-release-candidate.yml \
  .github/workflows/qt-release.yml
```

The native Windows build and packaging still need Windows CI, and desktop runtime
validation must be run separately on Windows. Production signing is not exercised by
ordinary PR validation.

References: [Cargo build timings](https://doc.rust-lang.org/cargo/reference/timings.html),
[GitHub cache matching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching),
[GitHub-hosted runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners).
