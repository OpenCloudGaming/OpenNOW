# core_gfn.streamer

Replaces `native/opennow-core/src/streamer.rs`.

## Where it differs from Rust

- **`StreamerService` is linear.** It owns a dedicated worker thread (`std.sys.Thread`), so whoever
  calls `new()` calls `release()` once. That does what Rust's `Drop` does: stop the child, join the
  worker. Methods take it by reference and may be called from any thread.
- **Functions that never read the service take no receiver:** `StreamerService.detect(settings)`,
  `validate_codec(settings)`, `prepare_embedded(params, settings)`, `embedded_session_settings`,
  `resolve_embedded_session`, `color_quality_choices` and `codec_choices`. Rust gives the first
  three an unused `&self`.
- **Methods on a service value:** `start(params, settings)`, `status()`, `acceptance_snapshot()`,
  `stop(reason)`, `set_input_paused(paused)`, `control(action)`, `update_surface(params)` and
  `recording(params, enabled)`. All return `core_app.json.Value`; `status`, `acceptance_snapshot`
  and `stop` cannot fail.
