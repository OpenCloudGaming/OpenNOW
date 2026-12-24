# Activate update signing

Publication requires a protected `qt-update-signing` environment and an installed
production key. Each signing job runs separately on `ubuntu-24.04`; no manually registered `opennow-release-signer` is needed. The workflow does not
create the environment, configure its protections, or install a production key.

## Configure the protected signer

1. In the repository's Settings → Environments, create `qt-update-signing`.
2. Restrict deployments to `v*` tags. Do not allow `main`, feature branches, or pull-request refs.
3. Optional hardening: enable required reviewers. This fork has none configured, so a pushed tag
   signs and publishes without an approval step. "Prevent self-review" blocks every deployment
   when you are the only reviewer, so turn it on only once a second reviewer exists. Disable
   administrator bypass where the repository plan permits it.
4. Retain the separate signing jobs on `ubuntu-24.04`. Do not combine signing with
   platform build or test jobs.
5. Keep signing workspaces uncached. Each signing job checks for Python 3.11 or newer,
   OpenSSL 3, `jq`, and GNU checksum tools before accessing the seed. Do not execute
   candidate programs on the signer. Both jobs have a 30-minute deadline.
6. Retain this fork's production Ed25519 key outside CI; do not generate a replacement
   for already deployed fork clients. Add only its canonical
   base64-encoded 32-byte private seed as the environment secret
   `OPENNOW_UPDATE_ED25519_PRIVATE_KEY`. Do not put the seed in repository secrets,
   workflow inputs, CMake arguments, build artifacts, logs, or a developer message.
7. Use the public key recorded in `opennow-qt/packaging/update-public-key.base64`
   (`GsxSQqGrpFcvP+AMUdRKoTK3EMRHl8K4SwHrDxVlvUs=`) as the build's public key. The public key is not secret. The signing job derives it independently from the
   seed and rejects a mismatch.

Environment protections are part of the trust boundary. GitHub can create an environment
name referenced by a workflow without adding protections. Verify the tag rule (and reviewers,
if you enabled them) before the first release; the YAML cannot enforce those server-side
settings. Without reviewers, anyone who can push a `v*` tag can release, so limit who can push
tags. With reviewers, they approve the exact tagged source/workflow revision and should inspect
its workflow and packaging/signing scripts before allowing access to the seed. The signer
checks out only that immutable revision, with persisted Git credentials disabled, and
treats downloaded packages as data. Never execute downloaded artifacts or candidate
programs on the signer. Only the approved release tooling may run there.

## Publish the first update-enabled release

1. Push `main` to the fork.
2. Run `git tag vX.Y.Z && git push fork vX.Y.Z` on a `main` commit. The tag is the release
   version and must be newer than every release the fork has published (the run checks); `opennow-qt/CMakeLists.txt` does
   not need a bump.
3. The `qt-update-signing` job runs after the package build without an approval step, unless you
   enabled required reviewers.
4. Confirm the publisher verifies the signed set before it makes the draft release public.
   See [Qt releases](qt-release.md).

A manual `qt-ci` run builds unsigned test packages as workflow artifacts only. It never signs
or publishes, and its build can take an empty `public_key`; that build cannot download updates
because its signature policy is `unconfigured-fail-closed`.

Users running an upstream OpenNOW build, or an earlier build without this fork's key,
must manually download and install the first fork build once. That older application cannot securely
learn a trust key from release metadata. Do not bypass signature checks to bootstrap it.
Later updates require manifests signed by the already pinned key.

Update-manifest signing does not remove Windows publisher warnings or macOS Gatekeeper
warnings. Release notes use GitHub-generated changelogs; installation guidance and known
limitations are in [`qt-release.md`](qt-release.md). Update signing does not fix partner
authentication or streaming compatibility.

## Verify the repository contract without production credentials

Run the packaging and workflow tests:

```sh
python3 -m venv build/icon-tools
build/icon-tools/bin/python -m pip install -r opennow-qt/packaging/icon-requirements.txt
build/icon-tools/bin/python -m unittest discover -s opennow-qt/tests -p 'test_*.py'
actionlint -color=false .github/workflows/qt-ci.yml .github/workflows/qt-checks.yml \
  .github/workflows/qt-build.yml .github/workflows/qt-release-candidate.yml \
  .github/workflows/qt-release.yml
```

The signing tests generate ephemeral test-only keys, exercise the update-key preflight and the
manifest verification used at publish time, and the promotion tests run the production
inventory with sixteen fixture assets. Both reject mismatched keys, incomplete inventories, changed
packages, changed manifests, and invalid public inputs. No production seed is needed.

The platform-check action also runs `opennow-qt/tests/run_update_helper_integration.py`
with `python` on Windows x64 and `python3` on Linux x64 and macOS ARM64. That driver
builds the helper and candidate fixtures in a temporary Cargo target directory and
runs all four signed-helper integration tests with an ephemeral key. It runs only
on platform test workers, never on the protected release signer.
