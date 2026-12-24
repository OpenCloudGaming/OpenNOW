# The self-hosted Mac

macOS packages and iOS TestFlight uploads are built, and the macOS tests of pull requests run, on the fork owner's Mac mini, registered with
GitHub as a self-hosted runner. Its only label is `opennow-mac`; jobs that use it are:

| Workflow | Starts on |
| --- | --- |
| `ios-testflight.yml` | a push to `main` that changes the iOS app, or a manual run on `main` |
| `qt-release-candidate.yml`, called by `qt-release.yml` | a pushed `vX.Y.Z` tag |
| `qt-ci.yml`, job `macos-arm64` | a pull request from a branch of this repository |

It runs one job at a time. While the Mac is off or offline these jobs wait, for up to 24 hours, and
a release is not published until its macOS packages are built. A pull request that changes the desktop
app cannot be merged before its macOS tests passed here.

## What may run here

The repository is public and jobs run as the owner's own user, so anything accepted here can read
that user's files. Two things keep other code out:

- GitHub needs an owner's approval before any workflow runs for a pull request from outside
  (Settings → Actions → General).
- [`job-started.sh`](../.github/mac-runner/job-started.sh) runs on the Mac before the first step of
  every job. It accepts only the jobs in the table above and ends anything else at once. The Mac
  uses its own copy, so changing the file in the repository does not change what the Mac accepts.

Pull requests from forks and from bots are refused. To test one, review it and push it to a branch
of this repository.

Anyone who can push a branch to this repository can run code on the Mac before it is reviewed, as the same
user that signs releases. That code could change anything the user can, including the folders releases use
and the Mac's copy of `job-started.sh`. Pushing a branch therefore needs the same trust as publishing a
release: give write access only to people you trust with both. Never use `sudo` in the Mac's jobs.

## Setup

Install Xcode 27, and with Homebrew `cmake`, `ninja`, `nasm`, `pkg-config`, `python` and `xcodegen`. The
Mac must have Apple Silicon. Then, as the user that is logged in on the Mac:

1. Create `~/actions-runner-opennow` with mode 700 and unpack the
   [runner](https://github.com/actions/runner/releases) for `osx-arm64` in it, after checking its SHA-256.
2. Copy `job-started.sh` from the repository into that folder and make it read-only (`chmod 500`).
3. Create `.env` in that folder, with the folder's full path in place of `<runner>`:

   ```sh
   LANG=en_US.UTF-8
   ACTIONS_RUNNER_HOOK_JOB_STARTED=<runner>/job-started.sh
   RUNNER_TOOL_CACHE=<runner>/toolcache
   AGENT_TOOLSDIRECTORY=<runner>/toolcache
   CARGO_HOME=<runner>/cargo
   RUSTUP_HOME=<runner>/rustup
   RUSTUP_INIT_SKIP_PATH_CHECK=yes
   HOMEBREW_NO_AUTO_UPDATE=1
   ```

   Install [rustup](https://rustup.rs) into those folders, without letting it edit your shell's
   startup files. Otherwise the first job installs it and does edit them, which breaks a `cargo`
   you already have:

   ```sh
   curl -fsSL https://sh.rustup.rs | CARGO_HOME=<runner>/cargo RUSTUP_HOME=<runner>/rustup \
     sh -s -- -y --no-modify-path --default-toolchain none
   ```

4. Register it, with a token from Settings → Actions → Runners → New self-hosted runner:

   ```sh
   ./config.sh --url https://github.com/volturine/OpenNOW --token <token> \
     --name <name> --labels opennow-mac --no-default-labels
   ```

5. Put `<runner>/cargo/bin:` at the start of the `.path` file that step 4 created, so that jobs find
   rustup. Check that `/opt/homebrew/bin` is in it too.
6. Start it, now and at every login: `./svc.sh install && ./svc.sh start`.

`./svc.sh status` shows whether it runs. To remove it: `./svc.sh stop`, `./svc.sh uninstall`,
`./config.sh remove`, then delete the folder.

Rust and the Qt SDK stay in the runner's folder between jobs. `.github/scripts/prepare-mac-runner.sh`
downloads Qt the first time; delete `toolcache/opennow-qt` to download it again. Compiled Rust code stays
in `toolcache/opennow-rust`, so a release compiles only what changed; it is replaced when the
compiler, Xcode, or the vendored sources change. Delete it to build the next release from scratch.
The built SDL3 stays in `toolcache/opennow-sdl` and is rebuilt when its version, the compiler, or the recipe
changes. Pull requests keep their own copies of both in `arm64-checks`, so that a release does not pick up what they
compiled. This prevents mix-ups; it does not protect against code that writes to the other folders on purpose.
