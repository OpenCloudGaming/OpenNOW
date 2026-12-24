# The Mac jobs

macOS packages, iOS TestFlight uploads, and the macOS tests of pull requests run on the fork owner's Mac
mini. Each job gets a new virtual Mac, which is deleted when the job ends. The jobs are:

| Workflow | Starts on | Label |
| --- | --- | --- |
| `ios-testflight.yml` | a push to `main` that changes the iOS app, or a manual run on `main` | `opennow-mac` |
| `qt-release-candidate.yml`, called by `qt-release.yml` | a pushed `vX.Y.Z` tag | `opennow-mac` |
| `qt-ci.yml`, job `macos-arm64` | a pull request from a branch of this repository | `opennow-mac-checks` |

One job runs at a time, releases first. While the Mac is off or offline these jobs wait, for up to 24 hours,
and a release is not published until its macOS packages are built. A pull request that changes the desktop
app cannot be merged before its macOS tests passed here.

Docker cannot do this: on a Mac it runs Linux only.

## What a job can reach

- **Files, passwords, apps, clipboard, sound:** none of the Mac's. The virtual Mac has its own disk, and no
  folder is shared with it.
- **Network:** the internet only. [softnet](https://github.com/cirruslabs/softnet) blocks the Mac itself,
  the home network, and Tailscale, for IPv4 and IPv6.
- **GitHub:** the virtual Mac gets a runner configuration that works for one job. The GitHub login that creates it
  stays on the Mac. Release and TestFlight secrets come from GitHub environments, which only release
  tags and `main` can read.
- **Later jobs:** one disk with downloads and compiled code, the only thing that outlives a job. Releases and TestFlight
  share one, pull requests share another, and a virtual Mac sees only its own. A job works on a copy, which
  is kept only if GitHub confirms that this virtual Mac ran the job it was started for, and for a release only if
  that succeeded. Code from a pull request can therefore not reach a release before it is merged, but it can affect
  the macOS tests of later pull requests.

[`serve.py`](../.github/mac-runner/serve.py) decides which jobs get a virtual Mac. It asks GitHub what each waiting job
belongs to and ignores everything that is not in the table, pull requests from forks, and release or
TestFlight runs of a commit that `main` does not contain. If GitHub gives a virtual Mac to such a job anyway, because it
asks for the same label, the virtual Mac is stopped. The Mac runs its own copy, so changing the file in the repository changes
nothing until the owner installs it.

## Setup

The Mac needs Apple Silicon, Xcode 27 in `/Applications`, about 120 GB of free space, and `gh`, logged in as an
administrator of the repository. Everything is in `~/opennow-ci-vm` (mode 700):

1. Unpack [Tart](https://github.com/cirruslabs/tart/releases) to `~/opennow-ci-vm/tools/tart.app`, after
   checking its SHA-256.
2. Install [softnet](https://github.com/cirruslabs/softnet/releases). It filters the network as root, so it must belong to root:

   ```sh
   sudo install -d -o root -g wheel -m 755 /usr/local/libexec/opennow-ci
   sudo install -o root -g admin -m 4750 softnet /usr/local/libexec/opennow-ci/softnet
   ```

3. Build the image that every virtual Mac is copied from: `.github/mac-runner/build-image.sh`. It downloads about
   25 GB the first time and copies Xcode from the Mac.
4. Install and start the service: `.github/mac-runner/install.sh`. It starts again at every login.

## Upkeep

- `~/opennow-ci-vm/logs/service.log` lists the jobs. GitHub has the output of each job.
- After a change to `serve.py` or `guest-job.sh`, run `install.sh` again. This ends a running job.
- After an Xcode update, or when GitHub calls the runner outdated, run `build-image.sh` again. It pins
  the base image; for a newer macOS or runner, change the digest in the script first.
- Delete `disks/release.asif` or `disks/checks.asif` in `~/opennow-ci-vm` to start without earlier downloads and compiled code.
  The next job is then several minutes slower.
- To remove everything: `launchctl bootout gui/$(id -u)/io.github.volturine.opennow-ci`, then delete that file from
  `~/Library/LaunchAgents`, `~/opennow-ci-vm`, and `/usr/local/libexec/opennow-ci`.

`.github/scripts/prepare-mac-runner.sh` downloads the Qt SDK to the job's disk the first time. Compiled Rust code and SDL3
stay there too and are rebuilt when their version, the compiler, Xcode, or the recipe changes.
