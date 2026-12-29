# Design

## Overview

Crowding is a rail-only rewrite of `GET /rail/vehicle-positions.pb`. A timer polls `getTrainSchedule19Rec` for a few stations, parses `CAPACITY`, and keeps the newest fresh reading per train. Each vehicle-position response is the cached upstream protobuf plus those readings. The token manager is the one the proxy already uses for TrainData.

Content advisories (issue #12), `getTrainMap`, and `GetClosestStation` are not part of this design.

## Decisions

| Topic | Decision |
| --- | --- |
| Default | `NJT_OCCUPANCY` defaults to `on` when rail credentials are set. `NJT_OCCUPANCY=off` (or `false` or `0`) turns it off. `NJT_TRACK_BOARDS` stays off until set. |
| Endpoint | `getTrainSchedule19Rec` only. `getTrainSchedule` has the same `CAPACITY` and a large `STOPS` array. |
| Label | `label` is `CAR_NO`. `CAR_REST` is not appended. There is no GTFS-Realtime restroom field. |
| Shared fetch | One board fetch per station when track boards and crowding are both on. Track-only behaviour is unchanged when crowding is off. |
| Thresholds | `EMPTY_MAX_PERCENTAGE = 5`, `CRUSHED_MIN_PERCENTAGE = 130`. Named constants. Unverified. |
| First capacity element | `CAPACITY` is `[]` or one object in every sample. Extra elements are ignored after the first. |

## Architecture

```
timer
  -> Client::fetch_station_board(station)     # existing TrainData client
  -> TrackHub::store_board                     # only if this station is a track-board station
  -> OccupancyHub snapshot per station
GET /rail/vehicle-positions.pb
  -> realtime cache (upstream bytes)
  -> OccupancyHub::apply(bytes, StaticIndex)
  -> protobuf + x-njt-occupancy
```

`OccupancyHub` lives in `crates/njt-gtfs-rt-enhanced/src/occupancy/`. It does not mint tokens. `Config::open` builds one TrainData `Client` when either track boards or crowding need it, with the same `TokenStore` as rail, and clones that client into the hub that polls.

When crowding is off, `run` still starts `TrackHub::spawn` exactly as today.

When crowding is on, `run` starts the occupancy poll loop instead of `TrackHub::spawn`. That loop’s station list is:

- every occupancy station, interval = `NJT_OCCUPANCY_POLL_SECS`, also stored into `TrackHub` when that code is a track-board station and track boards are on
- every track-board station that is not already in the list, interval = `NJT_TRACK_POLL_SECS`, stored only into `TrackHub`

A shared station uses `min(occupancy interval, track interval)`. One `fetch_station_board` produces one body. Both parsers read it. Fetches inside a cycle are staggered by `interval / station count` so the process does not burst the portal.

`GET` handling never calls `fetch_station_board`. `prepare` for vehicle positions runs after `FeedCache`, matching `prepare_trips`.

## Data

### Board JSON that matters

All of these values are strings except `CAR_REST` (bool) and the arrays.

- `ITEMS[].CAPACITY` — `[]` or one object
- `VEHICLE_NO` — train number, the join key
- `CREATED_TIME` — `01-Dec-2026 03:05:25 PM`, America/New_York, no zone
- `CUR_PERCENTAGE`, `CUR_CAPACITY_COLOR` — whole train
- `SECTIONS[].CARS[]` — `CAR_NO`, `CAR_POSITION`, `CAR_REST`, `CUR_PERCENTAGE`, `CUR_CAPACITY_COLOR`

`PREV_*`, section percentages, latitude, and longitude are not used. A body that is not a JSON object yields an empty snapshot for that successful fetch (the previous snapshot is replaced with nothing). A transport error does not replace the snapshot.

### Reading

One train:

- `vehicle_no`
- `created_at` as UTC, from the Eastern wall time
- `status: Option<OccupancyStatus>` — `None` means omit train-level status (colour was not green, yellow, or red)
- `percentage: Option<u32>` — omitted when the train percentage does not parse, or when the train colour has no data
- `carriages: Option<Vec<Carriage>>` — numbered 1..N with gaps filled; `None` when no car is usable or a position repeats

A carriage has `id`, `label` (same string, both absent for a filled gap), `sequence`, `status`, and `percentage` (`i32`, `-1` when that car has no percentage).

### Colour

Compare the trimmed, upper-cased colour.

| Colour | Percentage | Status |
| --- | --- | --- |
| `#0B6623` | present and `<= 5` | `EMPTY` |
| `#0B6623` | missing or `> 5` | `MANY_SEATS_AVAILABLE` |
| `#FFD300` | any, including missing | `FEW_SEATS_AVAILABLE` |
| `#FF0000` | present and `>= 130` | `CRUSHED_STANDING_ROOM_ONLY` |
| `#FF0000` | missing or `< 130` | `STANDING_ROOM_ONLY` |
| anything else | | no train fields; car is `NO_DATA_AVAILABLE` and percentage `-1` |

Yellow stays `FEW_SEATS_AVAILABLE` even when the percentage is below 5 or above 130. The colour wins.

### Cars

Flatten every section’s `CARS`, drop a car with a blank `CAR_NO` or a `CAR_POSITION` that is not an integer `>= 1`, ignore a position above 32, and sort by position. Each missing position from 1 to the highest reported becomes a carriage with `NO_DATA_AVAILABLE`, `-1`, and no `id` or `label`. A repeated position omits the list. The synthetic yellow/red fixture has positions 2, 4, 5, and 7, so it emits seven carriages, with 1, 3, and 6 as no data.

`CAR_POSITION` is copied to `carriage_sequence`. The spec assumption is that 1 is the front of the train in its direction of travel. The proto tells consumers to discard the whole list when the sequence is not contiguous, which is why gaps are filled. Reported cars are never renumbered (issue #28).

### Join

For each `FeedEntity` that already has a `vehicle`:

1. Skip it when `occupancy_percentage` is set or `multi_carriage_details` is non-empty. An upstream `occupancy_status` on its own does not skip the vehicle: NJ Transit's feed sends a coarse status on every train (seen on 3 Dec 2026), and the reading replaces it.
2. Collect candidates: entity id, `vehicle.id`, `vehicle.label`, and the indexed train number for `trip.trip_id` when `StaticIndex` has that trip. Do not treat a raw `trip_id` as a train number. A GTFS trip id can be a small integer that collides with a train number.
3. Apply the fresh reading whose `VEHICLE_NO` matches any candidate via `same_train`.
4. Set train `occupancy_status` only when the reading has one. Set train `occupancy_percentage` only when the reading has one. Set `multi_carriage_details` only when the carriage list is present. If `vehicle.id` or `vehicle.label` is empty, fill it with `VEHICLE_NO`. Do not overwrite a value the upstream feed already sent, and do not set license plate or wheelchair fields.

Position, trip, stop, and timestamp are not otherwise changed. An entity without a `VehiclePosition` is not given one. `SECTION_POSITION`, `CAR_REST`, and `VEHICLE_TYPE` have no GTFS-Realtime slot and are not written.

The static index is the one `TrackHub` already builds when tracks are on (the default). When the index is not loaded yet, matching still uses the entity id and the vehicle id and label. That is the path the README describes for NJ Transit.

### Age

`CREATED_TIME` is parsed with `%d-%b-%Y %I:%M:%S %p` and `%d-%b-%Y %I:%M %p`, then interpreted in `America/New_York`. A nonexistent civil time (spring forward) is dropped. An ambiguous civil time (fall back) uses the earlier offset.

A reading is fresh when `created_at + NJT_OCCUPANCY_MAX_AGE_SECS > now`. The clock is the same `Clock` the token manager uses. Across stations, the newer `created_at` replaces the older one for that train.

### HTTP

`x-njt-occupancy` is `added` or `passthrough`, same pair of words as `x-njt-fares`. It is set on successful rail vehicle-position responses only.

`/healthz` gains:

- `occupancy` (bool)
- `occupancy_trains` (count of fresh readings)
- `occupancy_last_success` (RFC3339 UTC, or null)

Existing fields stay. `/healthz` stays unauthenticated.

### Environment

| Variable | Default | Rule |
| --- | --- | --- |
| `NJT_OCCUPANCY` | `on` | `off` / `false` / `0` disables polling. Requires rail credentials to do any work. |
| `NJT_OCCUPANCY_STATIONS` | `SE,NP,MP,TR` | Catalog codes. Unknown or empty fails. |
| `NJT_OCCUPANCY_POLL_SECS` | `180` | 120–86400. Full cycle of the occupancy stations. |
| `NJT_OCCUPANCY_MAX_AGE_SECS` | `1200` | 60–86400. Compared to `CREATED_TIME`, not to fetch time. |

Parsed even when the feature is off, so a bad value fails at startup the way `NJT_TRACK_POLL_SECS` does.

### Quota

Four stations every 180 seconds is `4 * 86400 / 180 = 1920` board calls per day, plus one TrainData `getToken` per Eastern day from the existing cap of 10.

With the default track-board list also on, `SE`, `NP`, `MP`, and `TR` are in both lists, so they are fetched on the 180 second cadence only. The other six track stations stay on the 600 second cadence: `6 * 144 = 864`. Together that is about 2,784 calls per day, inside the published 40,000 current-data budget. A failed call is not retried until that station’s next turn.

## Error handling

- Bad JSON on a successful HTTP body: empty snapshot for that station. No process failure.
- `fetch_station_board` error: log `station` and `error`. Keep the previous snapshot. Do not log the token.
- Undecodable vehicle-position bytes: return them unchanged and send `passthrough`.
- Poisoned locks: recover with `into_inner`, matching `TrackHub`.

## Testing

Synthetic fixtures only.

- Inline JSON for empty `CAPACITY`, each colour, a leading space, sorting, gaps, stale time, leading-zero match, and a pre-set upstream occupancy.
- `crates/njt-gtfs-rt-enhanced/fixtures/synthetic-yellow-red-grey.json` for the hand-written yellow, red, and grey cars. The file’s `_note` says it is synthetic. Positions have gaps, so the test expects a train-level red status and no-data carriages at 1, 3, and 6.
- A `BoardFetcher` test double. One poll round records `fetch_station_board` calls and nothing else. A station that is in both the track list and the occupancy list is requested once.
- HTTP tests against wiremock, as the existing proxy tests do. With crowding off, the vehicle response is unchanged and `x-njt-occupancy` is `passthrough`. With crowding on and an empty cache, the header is still `passthrough` and the board path is not called during the GET. `/healthz` shows the new fields.

No test uses a live host, a real token, or a captured board.

## Documentation

README gains a “Crowding” subsection under “What the proxy adds” and four rows in the environment table. The seat-scale note, the front-of-train assumption, and the unverified thresholds are in that subsection in plain language.

Rust items follow `AGENTS.md`: module map, and `# Arguments`, `# Returns`, `# Errors`, `# Panics`, `# Examples` on every function.

## `CAPACITY` shapes (issue #15)

| Shape | Status | Parser path |
| --- | --- | --- |
| `CAPACITY[0]` is a train object with `SECTIONS[].CARS[]` | Implemented, synthetic-fixture tests | `reading_from_item`, `carriages_from` |
| `CAPACITY[]` is one entry per car with `CUR_PASSENGER_COUNT` and a colour | Reported 3 Dec 2026, unconfirmed | `is_car_entry`, `reading_from_car_entries` |

The two paths share `car_from` (car colour and percentage through `map_car`) and `fill_gaps` (sort, position cap, repeat check, and gap filling), so the car rules cannot drift apart. The per-car path is chosen only when `CAPACITY[0]` has `CAR_NO` and `CAR_POSITION` and no `SECTIONS`; the train object seen so far has neither key at its top level, so its behaviour does not change.

For the per-car shape: no train-level status or percentage (no known key, and averaging cars would be a guess); entries for another `VEHICLE_NO` are skipped; the reading's `CREATED_TIME` is the oldest car's, so one stale car ages the reading out early; `CUR_PASSENGER_COUNT` is not read.

**TODO(#15):** map `CUR_PASSENGER_COUNT` to `occupancy_percentage` once a real payload shows the field, its scale, and the capacity divisor. The seat-based 133 figure in the assumptions is not enough to commit to.

### Unverified assumptions, status 3 Dec 2026

Cut-offs 5 and 130: unknown. `CAR_POSITION` 1 is the front: partly supported (on train 3852, 3 Dec 2026, positions 1 to 3 are the `Front` group on NJ Transit's DepartureVision page, then `Middle`, then `Back`; order within a group unconfirmed). Yellow on the network: seen (3 Dec 2026); red: not yet seen. Join to `vehicle-positions.pb`: partly checked (Trackside joins by train number; this proxy's own join is not checked against its feed). Percentage scale: unknown. Real `CAPACITY` shape: the sectioned shape is seen on live data, the one-entry-per-car shape is not.
