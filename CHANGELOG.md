# Changelog

All notable changes to NJT-GTFS-RT-Enhanced are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The container image `ghcr.io/tracksidetransport/njt-gtfs-rt-enhanced` has the same version
as the Cargo workspace and the `vX.Y.Z` git tag. See [RELEASING.md](RELEASING.md).

## [Unreleased]

## [0.1.4] - 2026-12-29

### Changed

- **A gap in car positions no longer drops the train's cars.** NJ Transit often lists only some of a
  train's cars. Each position it skips is now a carriage with `NO_DATA_AVAILABLE`, a percentage of
  `-1`, and no `id` or `label`, and every reported car keeps its own position. This reverses the
  0.1.0 decision. Two cars at the same position still drop the list, and a position above 32 is
  ignored (#28).

## [0.1.3] - 2026-12-11

### Fixed

- **Release 0.1.2 reported 0.1.1.** The `v0.1.2` tag was pushed before the version bump merged, so
  its image carries the 0.1.2 name but a binary that reports 0.1.1. Use 0.1.3, which has the same
  code and the matching version.

### Changed

- **Rail station names match njtransit.com's station list.** The rail `getGTFS` zip names some stops
  differently from the station list that DepartureVision shows (`PRINCETON JCT.` against
  `Princeton Junction Station`, `MSU` against `Montclair State University Station`). `/rail/gtfs.zip` now takes each rail station's `stop_name` from the
  checked-in table `data/stations/rail_station_names.csv`, matched on `stop_code`. Light rail and
  any stop not in the table keep the name the schedule gives.
- **Trip headsigns follow the renamed stop.** A trip's `trip_headsign` (`NEW YORK PENN STATION`,
  `TRENTON TRANSIT CENTER`) is rewritten to the new name of the stop it matches, so destination
  names on departure boards read the same as the station names. Headsigns that match no stop are
  left as the schedule gives them.

## [0.1.1] - 2026-12-03

### Fixed

- **Car crowding is merged again on live trains.** NJ Transit's own vehicle feed now sends a
  coarse `occupancy_status` on every train (`EMPTY`, `MANY_SEATS_AVAILABLE` or
  `NO_DATA_AVAILABLE`), with no percentage and no cars. The proxy treated that status as upstream
  occupancy and skipped every train, so `/rail/vehicle-positions.pb` had no TrainData percentage
  and no `multi_carriage_details`. A matching TrainData reading now replaces a status that comes
  alone. A vehicle whose upstream feed has its own percentage or cars is still left as sent.

## [0.1.0] - 2026-12-03

First versioned release, and the first published container image.

### Added

- **Plain GET access to NJ Transit's feeds.** A local HTTP server serves NJ Transit rail and bus
  GTFS (`/rail/gtfs.zip`, `/bus/gtfs.zip`) and GTFS-Realtime (`/rail/*.pb`, `/bus/*.pb`) as
  ordinary GETs. It handles NJ Transit's `POST` and token flow, mints tokens only when needed,
  caches them (optionally in a mode-`0600` file via `NJT_TOKEN_CACHE`), and stops at a local cap
  of 10 mints per API per America/New_York day. It never calls `isValidToken`. Responses are
  cached, `/healthz` reports which APIs are on, and `NJT_PROXY_ACCESS_KEY` protects the feeds when
  the server listens beyond loopback (#1).
- **Rail fares** in `/rail/gtfs.zip`, as Fares v2 plus legacy `fare_attributes.txt` /
  `fare_rules.txt` (#2):
  - njtransit.com trip-planner prices win over the 2026 PDF charts. The PDF amount is kept only
    where the planner has no price (#4).
  - Every remaining station pair the planner can price is included. Pairs with no single
    through ticket are listed in `data/fares/gaps.csv` (#7).
  - Printed fare zones are listed as GTFS areas (#9).
- **Light rail fares**: one flat fare each for Hudson-Bergen Light Rail, Newark Light Rail and
  the River LINE, on the `njt_light_rail` network (#5).
- **Wheelchair boarding** on rail stops, from NJ Transit's public station list (#6).
- **Track assignments and platform stops** (#3):
  - `/rail/gtfs.zip` gains one platform stop per public track at ten major stations, modelled
    on MBTA's commuter-rail platforms.
  - `/rail/trip-updates.pb` sets `assigned_stop_id` from the track NJ Transit already sends in
    `stop_headsign`, with no extra NJ Transit calls.
  - An empty `trip_id` on an added trip is filled when its train number identifies one
    scheduled trip.
  - TrainData station-board polling is an optional fallback (`NJT_TRACK_BOARDS=on`).
- **Car crowding** on `/rail/vehicle-positions.pb`, from TrainData `CAPACITY`: train-level
  `occupancy_status` and `occupancy_percentage`, plus one `multi_carriage_details` entry per car
  when car positions run 1..N (#14). Both reported `CAPACITY` shapes are parsed (#16).
- **Spec checks in CI**: the MobilityData GTFS and GTFS-Realtime validators, plus Rust rule
  tests, run on synthetic proxy output for every pull request (#32).
- **Container image**: a multi-arch (`linux/amd64`, `linux/arm64`) image that runs as a
  non-root user. CI builds and smoke-tests every image change, a `vX.Y.Z` tag publishes it to
  GHCR, and the repo ships a `docker-compose.yml` and `RELEASING.md` (#23).
- **Documentation**:
  - gtfs-mcp client setup.
  - Live evidence on the `CAPACITY` shape, car order and colours (#18).
  - Colour thresholds versus the 3-icon crowding display (#29).
  - Why gapped or duplicate car positions are dropped (#30).

### Changed

- **Renamed** the crate, binary and image from `njt-gtfs-proxy` to `njt-gtfs-rt-enhanced`, and
  the repository to `TracksideTransport/NJT-GTFS-RT-Enhanced`. `NJT_*` environment variables
  are unchanged. The example token-cache path is now `/var/lib/njt-gtfs-rt-enhanced` (#22).
- **Crowding is on by default** when rail credentials are set (`NJT_OCCUPANCY=off` turns it off).
  An empty `vehicle.id` and `vehicle.label` are filled with the official train number (#20).
- **Spec fix**: when the proxy fills a `trip_id`, an `ADDED` schedule relationship becomes
  `SCHEDULED`, because the trip is in the static schedule (#32).
- **Gapped or duplicate car positions** still drop the whole carriage list. Cars are not
  renumbered and no placeholder cars are added. This is now the recorded decision (#26, #30).

### Fixed

- A station list with no codes is a configuration error, so the board poller can no longer spin
  forever (#9).
- The track index counts as ready only when a zip parses, reloads after the static TTL, and
  waits five minutes after a failed fetch instead of retrying on every request (#9).
- The fare and platform zip rewrite runs off the async workers. If it panics, the upstream zip is
  served (#9).
- One malformed fare CSV row no longer drops every fare (#9).
- Underground fare priority, trip lookup, the fare header, and board track labels (#9).

[Unreleased]: https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced/compare/v0.1.4...HEAD
[0.1.4]: https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced/releases/tag/v0.1.0
