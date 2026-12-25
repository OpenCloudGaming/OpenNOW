# Update parity

`./run.py` compiles the shipping Rust modules into a small driver, builds `core_app.update_parity.main`,
generates fixed-seed cases, runs both programs on them and compares every line. `-v` also counts the
kinds of result. It exits with 1 when a line differs.

- `manifest`: a pinned key and a manifest per case. Covers wrong and malformed keys, small-order and
  non-canonical signature points, tampered fields, signed but invalid fields, repeated, unknown, missing
  and mistyped JSON fields, and damaged bytes.

One known difference is counted apart: for a string that is not UTF-8, serde_json reports the column of
the bad byte and `core_app.json` the column of the closing quote. Both refuse the document.
