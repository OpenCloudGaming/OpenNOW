# core_gfn/catalog

The catalog half of `native/opennow-core/src/gfn/`: `catalog.rs`, `catalog_actions.rs`,
`store_launch.rs`, `dlss_support.rs`, and the catalog parsers of `gfn.rs`.

| File | Namespace | Holds |
|---|---|---|
| `parse.blood`, `panels.blood` | `core_gfn.gfn` | Parsers and image URLs from `gfn.rs`; `fetch_panels_document` |
| `games.blood`, `queries.blood`, `documents.blood`, `payload.blood` | `core_gfn.gfn.catalog` | Game mapping, GraphQL texts, request variables, reading an answer |
| `launch.blood`, `mutation.blood` | `core_gfn.gfn.catalog_actions` | Launch decisions; library and favorite updates |
| `store_target.blood` | `core_gfn.gfn.store_launch` | The rules of a Steam store launch |
| `dlss_titles.blood`, `dlss_catalog.blood`, `folding.blood` | `core_gfn.gfn.dlss_support` | Title matching; the list's download and refresh |

## Not ported yet

The methods of `GfnService`, which wait for that struct: `catalog_languages`, `catalog_definitions`,
`catalog_game`, `library_catalog`, `store_local_catalog`, `store_catalog`, `store_presentation`,
`catalog_document`, `store_cache_scope`, `check_catalog_revision`, `invalidate_catalog`,
`admit_catalog_action`, `catalog_launch_inspect`, `catalog_mutate`, `catalog_favorites`, `store_games`
and `store_launch_inspect`. The Rust tests that run them against a fake server wait with them.

## Where it differs from Rust

- `eligible_store_target` and `resolved_store_target` return positions in the game list, not references:
  Blood does not return a view made through a local `json.Ref`.
- `LaunchDecision.message` is an owned `str`.
- What Rust writes inline in its service methods is separate functions here: the request variables, the
  exact-game query, `Mutation.query`, `mutation_answer` and `parse_favorites`.
- `DlssCatalog` takes its cache as `Shared<StoreCache>`, for its download thread. Rust leaves that thread
  behind at exit; `DlssCatalog.release` cancels the download and joins it.
- `DlssCatalog.index` returns a `Shared<DlssIndex>` to release. `DlssCatalog.annotate` does both steps.
- `folding.blood` holds the ASCII that NFKD leaves of each character, not all of NFKD, because titles keep
  nothing else. `folding.py` writes it from Unicode 17.0.0's `UnicodeData.txt`.
- Rust's `url` never lets `..` remove a path segment that looks like a Windows drive letter, and `std.url`
  does. `sized_artwork_url` corrects for it.

`client_for_settings` needs `std.sys.Env`, and the environment in `std.sys.Host` cannot be used from a
`fork`. `std.sys.Env.Snapshot` can.

## Comparing with Rust

`python3 core_gfn/catalog/parity/compare.py --cases 6000` runs both on generated documents, malformed ones
included, and `normalize_title` on every Unicode character. For `request` cases, the Rust half calls the real
service against a local server and records the body it sends.
