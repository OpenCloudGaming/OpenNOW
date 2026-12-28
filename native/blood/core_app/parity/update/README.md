# Update parity

`./run.py` compiles the shipping Rust modules into a small driver, builds `core_app.update_parity.main`,
generates fixed-seed cases, runs both programs on them and compares every line. `-v` also counts the
kinds of result. It exits with 1 when a line differs.

- `manifest`: a pinned key and a manifest per case. Covers wrong and malformed keys, small-order and
  non-canonical signature points, tampered fields, signed but invalid fields, repeated, unknown, missing
  and mistyped JSON fields, and damaged bytes.

- `case`: the letter-case key of every Unicode character, which finds two archive entries that are one file
  on Windows or macOS. Rust's final sigma is mapped to the plain one first, as `path_key` does. Blood's tables are Unicode 18 and Rust's 17, so Blood may pair more letters.
- `archive`: whole ZIP files, extracted by both; the result is the refusal or every path, mode, size, checksum
  and link target. Covers traversal, device names, case aliases, links, special files, sizes over the limits,
  ZIP64, prefixed and trailing data, several end records, extra fields, repeated names and damaged bytes.

- `transaction`: the plan, outcome and acknowledgement files of an update.

`./helper.py` runs the signed-package tests of the Rust helper with every mix of Rust and Blood helper and
application. On Linux and Windows it also mixes the cores that prepare an update; on Linux it spoils updates in 17 ways that both must
refuse with the same words. `./updater.py COUNT` drives both update services through generated releases, downloads and
faults on a local server. `./programs.py COUNT` compares `opennow-update-manifest`, `opennow-license-report` and
`opennow-acceptance-verify`. All three need `openssl` 3; `.github/workflows/blood.yml` runs them on Windows and
macOS.

`./upgrade.py KIND RELEASED_PACKAGE BLOOD_PACKAGE` works with whole applications: the released 1.0.8 updates itself to a
Blood build, that one to a newer one, and 1.0.8 comes back, all on one filled profile. It also stops the helper halfway
and offers an application that does not start. On Linux:

    ../core/with_keyring.sh xvfb-run -a python3 upgrade.py appimage OpenNOW-Qt-1.0.8-Linux-x64.AppImage BLOOD.deb

One known difference of `archive` is counted apart. A damaged deflate stream may refer to data before its start: miniz_oxide
reads zeros there, `std.compress.deflate` refuses. Rust accepts such an archive only when its checksum was made
for the damaged data. Where both refuse, they may name a different fault of the same stream.
