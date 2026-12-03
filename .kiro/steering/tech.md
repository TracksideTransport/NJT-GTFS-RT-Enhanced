# Technology

## Stack

- Rust 1.85 or newer. Edition 2021. Two workspace crates: `njt-client` and `njt-gtfs-rt-enhanced`. There is no default package, so Cargo commands pass `--workspace`.
- HTTP server: axum 0.8 on Tokio.
- Upstream client: reqwest (rustls) inside `njt-client`. Tokens go through `TokenManager` and an optional mode-`0600` file (`NJT_TOKEN_CACHE`).
- GTFS-Realtime: `gtfs-realtime` 0.2 (prost). Vehicle occupancy uses `VehiclePosition.occupancy_status`, `occupancy_percentage`, and `multi_carriage_details` (`CarriageDetails`).
- Time zone: `chrono` and `chrono-tz`. Board timestamps are America/New_York wall times with no offset in the text.
- Config is environment variables only. `Config::from_vars` ignores unknown names so unrelated secrets are not kept.

## Token and polling limits

- Rail `getToken` and TrainData `getToken` each share a budget of 10 calls per America/New_York day with `isValidToken` on that API. This proxy never calls `isValidToken`. Do not raise `TokenPolicy::daily_cap` above 10.
- Crowding reuses the TrainData `Client` and the same `TokenStore` as the rail client. The only TrainData method the poller calls is `Client::fetch_station_board` (`getTrainSchedule19Rec`). A mint happens only inside that existing method when no usable token is cached.
- Station boards are polled on a timer and served from memory. A client GET never triggers an upstream board call.
- Default crowding stations are Secaucus upper (`SE`), Newark Penn (`NP`), Metropark (`MP`), and Trenton (`TR`): four mid-route boards every 180 seconds, about 1,920 TrainData calls per day. The portal current-data budget is about 40,000 calls per day. Origin terminals are not in the default set because boards there have empty `CAPACITY`.
- When track boards are also on, a station that both features need is fetched once per cycle. The cycle for that station is the shorter of the two intervals.

## Tests and secrets

- Tests use synthetic JSON and a local mock. They do not open the network and do not embed portal credentials, tokens, or captured NJ Transit bodies.
- The yellow/red/grey crowding fixture is hand-written. It is not a captured response.
- Examples in rustdoc must compile. An example that would contact NJ Transit is `no_run` and uses the placeholders `username` and `password`.

## Documentation lints

Every public and private item is documented. Crate docs include a module map and an example. Functions document `# Arguments`, `# Returns`, `# Errors`, `# Panics`, and `# Examples`.

The crates deny `missing_docs`, `clippy::missing_docs_in_private_items`, `clippy::missing_errors_doc`, `clippy::missing_panics_doc`, `rustdoc::broken_intra_doc_links`, and `rustdoc::private_intra_doc_links`. `clippy.toml` sets `check-private-items`.

## CI

`.github/workflows/ci.yml` already runs, on pull requests and on pushes to `main`:

- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets --locked -- -D warnings` (this compiles every target)
- `cargo test --workspace --locked`
- `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --bins --no-deps --document-private-items --locked`

`--bins` is required so the binary crate is documented. No second workflow is added for crowding. The same four commands are the local gate before a pull request, from a clean tree.

`protoc` (`protobuf-compiler`) must be installed. The `gtfs-realtime` crate compiles its `.proto` during the build.
