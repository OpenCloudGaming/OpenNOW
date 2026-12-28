# Blood port of two backend slices

An experiment to answer one question. Can OpenNOW's Rust backend move to [Blood](https://blood-lang.org/), and is it faster? Nothing in the shipping CMake or Cargo builds, packaging or CI refers to this directory.

| Slice | Blood | Shipped Rust it ports |
|---|---|---|
| Plaintext NVST video receive: RTP and GS headers, reordering, FEC repair, access-unit assembly | `blood/nvst/` | `opennow-streamer-transport/src/nvst.rs` |
| Catalog response: JSON bytes to the games the UI gets, as JSON | `blood/catalog/` | `opennow-core/src/gfn/catalog.rs` and helpers |

SRTP, session state, audio and HTTP are outside the slices.

## Run it

You need Linux x86-64 with AVX2, Rust, Python 3.12, `taskset`, GNU `time`, Clang 16 or newer, and Blood 0.0.23. Download [Blood's installer](https://raw.githubusercontent.com/anomalyco/blood/HEAD/tools/install/install.sh), read it, run `sh install.sh`, then:

```sh
export PATH="$HOME/.blood/bin:$PATH"
cd experiments/blood-port
./bench.py                                              # build, compare outputs, time; about 4 minutes
(cd blood && blood test && blood check && blood lint)   # the ported tests
```

`bench.py` stops before timing if any output differs. It writes its tables to `out/results.md`. Use `--core N` to pick the core the timed runs are pinned to.

## How the comparison works

- `rust/build.rs` copies the measured functions out of the shipping sources at build time, so the Rust side is the code OpenNOW ships. The release profile and crate versions match too. `rust/src/catalog.rs` restates the few lines that take a `reqwest::Response`.
- `rust/src/generate.rs` writes every input from fixed seeds. There is no captured stream or account data.
- Each program has the same commands: `parity FILE` prints every result, `bench FILE N` times N passes.
- "Same shape" is Rust with the two changes the Blood streamer code happens to make: FEC tables built at compile time, and a start-code scan that tests two zeros first.

`blood/catalog/casing.blood` is generated: `rust/target/release/generate casing blood/catalog/casing.blood`.
