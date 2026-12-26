# core_gfn/catalog

The catalog half of `native/opennow-core/src/gfn/`: `catalog.rs`, `catalog_actions.rs`,
`store_launch.rs`, `dlss_support.rs`, and the catalog parsers of `gfn.rs`.

| File | Namespace | Holds |
|---|---|---|
| `library.blood`, `store.blood`, `changes.blood`, `inspect.blood`, `definitions.blood`, `requests.blood` | `core_gfn.gfn` | The catalog methods of `GfnService`: library and exact games, the Store, updates and favorites, launch checks, definitions, and what they share |
| `parse.blood`, `panels.blood` | `core_gfn.gfn` | Parsers and image URLs from `gfn.rs`; `fetch_panels_document` |
| `games.blood`, `queries.blood`, `documents.blood`, `payload.blood` | `core_gfn.gfn.catalog` | Game mapping, GraphQL texts, request variables, reading an answer |
| `launch.blood`, `mutation.blood` | `core_gfn.gfn.catalog_actions` | Launch decisions; library and favorite updates |
| `store_target.blood` | `core_gfn.gfn.store_launch` | The rules of a Steam store launch |
| `dlss_titles.blood`, `dlss_catalog.blood`, `folding.blood` | `core_gfn.gfn.dlss_support` | Title matching; the list's download and refresh |

## Where it differs from Rust

- `eligible_store_target` and `resolved_store_target` return positions in the game list, not references:
  Blood does not return a view made through a local `json.Ref`.
- `LaunchDecision.message` is an owned `str`.
- What Rust writes inline in its service methods is separate functions here: the request variables, the
  exact-game query, `Mutation.query`, `mutation_answer` and `parse_favorites`.
- `admit_catalog_action` returns a linear `CatalogPermit`, given back with `finish_catalog_action`. Rust gives
  its permit back when it is dropped.
- `fetch_panels_document` takes its endpoint. Rust always uses the live address, even in its tests.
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

`service_parity_tests.blood` replays whole service calls: `testdata/service.jsonl` holds the requests the Rust
service sent and the results it returned. To compare more of them:

    python3 core_gfn/catalog/parity/compare.py --cases 800 --seed 22 --record /tmp/service.jsonl
    T='core_gfn.gfn.every catalog service call matches the recorded rust one'
    CATALOG_SERVICE_PARITY=/tmp/service.jsonl blood test "$T" --timeout="$T=1500"

`compare.py --cases 90 --seed 5 --longest 14000` wrote the file in `testdata`.
