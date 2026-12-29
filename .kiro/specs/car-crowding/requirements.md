# Requirements

## Introduction

NJ Transit’s developer vehicle-position feed does not carry how full each car is. The TrainData station board `getTrainSchedule19Rec` already returns that load in `ITEMS[].CAPACITY` for trains that are under way. This feature copies that reading onto `GET /rail/vehicle-positions.pb` as GTFS-Realtime occupancy, without a new token mint and without calling NJ Transit on each client request.

Issue #12 (content advisories) is out of scope. `getTrainMap` and `GetClosestStation` are out of scope.

### Assumptions (unverified)

These are recorded here, in the design, and in the code comments. They are not NJ Transit documentation.

1. **Thresholds.** NJ Transit does not publish the percentages. Green at or below 5 is `EMPTY`. Red at or above 130 is `CRUSHED_STANDING_ROOM_ONLY`. The colour wins over the percentage except for those two cuts.
2. **`CAR_POSITION`.** Position 1 is the first car in the direction of travel, which is what `carriage_sequence` means. In the Secaucus sample, positions 1 and 2 sat in the `Front` section.
3. **Seat scale.** Car percentage is about passengers divided by 133, so the number looks seat-based. GTFS-Realtime treats 100 as seated plus standing. The integer is copied through and not rescaled, so it can understate that scale.
4. **Vehicle identity.** The exploration did not capture a live vehicle-position feed. The join follows the README: NJ Transit leaves `trip_id` empty and puts the train number on the feed entity id. `vehicle.id`, `vehicle.label`, and a static `trip_short_name` are extra keys.
5. **Upstream occupancy.** Since at least 3 Dec 2026 the vehicle-position feed sets a coarse `occupancy_status` on every train (`EMPTY`, `MANY_SEATS_AVAILABLE` or `NO_DATA_AVAILABLE`), with no percentage and no cars. A TrainData reading replaces that status. Upstream percentage or cars would be left as sent.

6. **`CAPACITY` shape (issue #15).** Two shapes are on record. (a) Implemented: `CAPACITY[0]` is one train object with `SECTIONS[].CARS[]`. (b) Reported only, unconfirmed: `CAPACITY[]` has one entry per car, each with `CUR_PASSENGER_COUNT` and a crowding colour. Neither has a real payload in this repo.
7. **Yellow and red.** Only green was seen, on 1 Dec 2026. Yellow and red are expected to be rare and are tested on synthetic fixtures only.
8. **Per-car passenger count.** TODO(#15): how `CUR_PASSENGER_COUNT` maps to `occupancy_percentage` is unknown (capacity divisor, seat-based or not). It is not read.

## Requirements

### Requirement 1: Opt-in polling

**User story:** As a feed consumer, I want crowding and consist on the vehicle-position feed by default, and as an operator I want `NJT_OCCUPANCY=off` to stop those TrainData calls.

#### Acceptance criteria

1. WHERE `NJT_OCCUPANCY` is unset and both rail credentials are set, the proxy SHALL poll TrainData `getTrainSchedule19Rec` for crowding and consist.
2. WHEN `NJT_OCCUPANCY` is `on` and both rail credentials are set, the proxy SHALL poll TrainData `getTrainSchedule19Rec`.
3. IF `NJT_OCCUPANCY` is `off`, or rail credentials are missing, THEN the proxy SHALL NOT poll for crowding.
4. The proxy SHALL accept the same on/off words as `NJT_TRACK_BOARDS` (`on`, `off`, `true`, `false`, `1`, `0`) and SHALL reject any other value at startup.
5. WHERE crowding is on, `GET /healthz` SHALL report that it is on, the time of the last successful board fetch (or null), and how many trains still have a fresh reading.

### Requirement 2: Stations, cache, and cadence

**User story:** As an operator, I want a few mid-route stations polled on a slow timer, so the daily board budget stays small.

#### Acceptance criteria

1. WHERE `NJT_OCCUPANCY_STATIONS` is unset, the proxy SHALL poll `SE`, `NP`, `MP`, and `TR` only.
2. WHEN the operator sets `NJT_OCCUPANCY_STATIONS`, the proxy SHALL poll that subset of the existing station catalog, in order, without duplicates.
3. IF a code is not in the catalog, or the value names no station, THEN startup SHALL fail and the message SHALL name `NJT_OCCUPANCY_STATIONS`.
4. WHERE `NJT_OCCUPANCY_POLL_SECS` is unset, one full cycle of the occupancy stations SHALL be 180 seconds.
5. IF `NJT_OCCUPANCY_POLL_SECS` is outside 120 through 86400, THEN startup SHALL fail.
6. The proxy SHALL keep one board body per station in memory and SHALL NOT call NJ Transit because a client requested vehicle positions.
7. The proxy SHALL stagger station fetches inside the cycle. It SHALL NOT fire every station in the same instant.
8. WHEN a station fetch fails, the proxy SHALL keep that station’s previous readings and SHALL log the station code and the error without the token.
9. WHEN both crowding and `NJT_TRACK_BOARDS` are on, the proxy SHALL fetch a station that both features need once per cycle and SHALL give that body to both parsers. The cycle for a shared station SHALL be the shorter of the two intervals. Stations only the track poller needs SHALL stay on the track interval.
10. WHERE only track boards are on, the existing track poller SHALL keep its current behaviour.

### Requirement 3: Token budget

**User story:** As an operator, I want crowding to reuse the token I already cache, so the ten-mint daily cap is not spent twice.

#### Acceptance criteria

1. The crowding poller SHALL call only `Client::fetch_station_board` on the existing TrainData client.
2. The proxy SHALL NOT add a `getToken` call path, SHALL NOT call `isValidToken`, and SHALL NOT raise `TokenPolicy::daily_cap` above 10.
3. The TrainData client SHALL use the same `TokenStore` as the rail client (`NJT_TOKEN_CACHE` when that path is set).
4. A unit test SHALL show the poller invokes `fetch_station_board` and no other client method.

### Requirement 4: Colour and percentage

**User story:** As a rider, I want the app’s green, yellow, and red crowding colours as GTFS-Realtime occupancy.

#### Acceptance criteria

1. The proxy SHALL trim and upper-case a colour before comparing it. A leading space, as on `PREV_CAPACITY_COLOR`, SHALL NOT change the match.
2. WHEN the colour is `#0B6623` and the percentage is present and at most 5, the proxy SHALL set `EMPTY`.
3. WHEN the colour is `#0B6623` and the percentage is missing or greater than 5, the proxy SHALL set `MANY_SEATS_AVAILABLE`.
4. WHEN the colour is `#FFD300`, the proxy SHALL set `FEW_SEATS_AVAILABLE` for any percentage.
5. WHEN the colour is `#FF0000` and the percentage is present and at least 130, the proxy SHALL set `CRUSHED_STANDING_ROOM_ONLY`.
6. WHEN the colour is `#FF0000` and the percentage is missing or below 130, the proxy SHALL set `STANDING_ROOM_ONLY`.
7. IF the colour is anything else, empty, or not a string, THEN a car SHALL be `NO_DATA_AVAILABLE` with `occupancy_percentage` `-1`, and the train-level occupancy fields SHALL be omitted.
8. The proxy SHALL ignore section-level percentages and all `PREV_*` fields. The colour SHALL decide the status; the two thresholds above are the only percentage cuts.
9. The constants 5 and 130 SHALL be named, documented as unverified, and covered by tests.
10. WHEN a train-level percentage parses as a non-negative integer, the proxy SHALL copy it to `occupancy_percentage` without rescaling. An unparsable train percentage SHALL omit that field. The README SHALL say the source scale looks seat-based.

### Requirement 5: Cars

**User story:** As a rider, I want one GTFS-Realtime carriage per physical car, in order from the front of the train.

#### Acceptance criteria

1. The proxy SHALL flatten `SECTIONS[].CARS[]` and sort by `CAR_POSITION` ascending.
2. The proxy SHALL emit one `CarriageDetails` per reported car, without renumbering: `id` and `label` from `CAR_NO`, `carriage_sequence` from `CAR_POSITION`, plus that car’s status and percentage.
3. IF a position from 1 to the highest reported is missing, THEN the proxy SHALL emit a `CarriageDetails` at that `carriage_sequence` with `NO_DATA_AVAILABLE`, `-1`, and no `id` or `label`. IF a position is duplicated, THEN the proxy SHALL omit `multi_carriage_details` for that train and SHALL still set train-level occupancy when the train colour is known.
4. A car with no usable `CAR_NO` or `CAR_POSITION` SHALL be dropped before gaps are filled. A `CAR_POSITION` above 32 SHALL be ignored.
5. The proxy SHALL NOT emit `NOT_BOARDABLE`. `CAR_REST` SHALL NOT be copied into `label` (`label` is `CAR_NO` only).
6. A car whose colour is known SHALL use Requirement 4 for `occupancy_status`. Its `occupancy_percentage` SHALL be the parsed integer, or `-1` when the percentage does not parse.
7. Except for a missing position under criterion 3, the proxy SHALL NOT invent a carriage for a locomotive or any car that is not in `CARS[]`.

### Requirement 6: Join and staleness

**User story:** As a feed consumer, I want crowding on the vehicle that is already in the feed, and I do not want a reading that is older than the cutoff.

#### Acceptance criteria

1. The proxy SHALL join `CAPACITY[0].VEHICLE_NO` to an existing vehicle entity with `tracks::same_train`. Leading zeros SHALL match.
2. The candidate train numbers SHALL be the feed entity id, `VehicleDescriptor.id`, `VehicleDescriptor.label`, and, when the static index can resolve `TripDescriptor.trip_id`, that trip’s train number (`trip_short_name`).
3. The proxy SHALL NOT create a feed entity. A reading with no matching vehicle SHALL be dropped.
4. IF the vehicle already has `occupancy_percentage` or a non-empty `multi_carriage_details`, THEN the proxy SHALL leave that vehicle unchanged. An upstream `occupancy_status` with neither of those SHALL be replaced by the reading.
5. WHERE several stations report the same train, the proxy SHALL keep the reading with the newest `CREATED_TIME`.
6. `CREATED_TIME` SHALL be read as America/New_York wall time. A reading older than `NJT_OCCUPANCY_MAX_AGE_SECS` (default 1200) SHALL be ignored. An unparsable timestamp SHALL be ignored.
7. IF `NJT_OCCUPANCY_MAX_AGE_SECS` is outside 60 through 86400, THEN startup SHALL fail.
8. `CAPACITY: []` SHALL produce no reading. WHEN `CAPACITY` has more than one element, the proxy SHALL use the first only.
9. A failed poll SHALL leave the previous station snapshot in place until its `CREATED_TIME` values age out. A successful poll SHALL replace that station’s snapshot.

### Requirement 7: HTTP response

**User story:** As a feed consumer, I want a normal vehicle-position protobuf, plus a header that says whether crowding was added.

#### Acceptance criteria

1. `GET /rail/vehicle-positions.pb` SHALL decode the upstream protobuf, merge fresh readings, and re-encode. Position, trip, stop, and timestamp fields SHALL stay as sent except for the occupancy fields this feature sets.
2. The response SHALL include `x-njt-occupancy: added` when at least one vehicle changed, and `x-njt-occupancy: passthrough` when crowding is off, the body is not a feed, or nothing changed.
3. Bus vehicle positions SHALL NOT gain the header and SHALL NOT be rewritten.
4. The realtime response cache SHALL keep storing upstream bytes. Crowding SHALL be applied on the way out, using `NJT_RT_TTL_SECS` as the cache TTL.
5. The README SHALL document the feature, the colour map, the assumptions in the introduction, the default stations, the poll arithmetic, and the new environment variables.

### Requirement 8: Tests without the network

**User story:** As a maintainer, I want the colour map and the poller proved from fixtures, so CI never holds a portal secret.

#### Acceptance criteria

1. Unit tests SHALL cover empty `CAPACITY`, each colour, a trimmed leading space, car sorting, non-contiguous positions, a stale `CREATED_TIME`, an unmatched train, a train matched with a leading zero, an upstream percentage or carriage list that must be kept, and an upstream status alone that the reading replaces.
2. Tests SHALL include the synthetic yellow/red/grey fixture. That file SHALL say it is synthetic.
3. Tests SHALL NOT perform a network call and SHALL NOT contain a portal username, password, token, or a captured NJ Transit body.
4. `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo test --workspace --locked`, and the rustdoc command in `AGENTS.md` SHALL pass.

### Requirement 9: Reported one-entry-per-car shape (unconfirmed)

**User story:** As a maintainer, I want the parser to cope with the shape the owner reported without inventing field names, so a real payload of either form does not break crowding.

#### Acceptance criteria

1. WHEN `CAPACITY[0]` has `CAR_NO` and `CAR_POSITION` and has no `SECTIONS`, the proxy SHALL treat the whole `CAPACITY` array as one entry per car.
2. WHERE `CAPACITY[0]` does not match criterion 1, the proxy SHALL behave as in Requirements 4 to 6, unchanged.
3. The proxy SHALL read an entry only through `VEHICLE_NO`, `CREATED_TIME`, `CAR_NO`, `CAR_POSITION`, `CUR_CAPACITY_COLOR`, and `CUR_PERCENTAGE`, and SHALL NOT read `CUR_PASSENGER_COUNT` or any other key.
4. The proxy SHALL skip entries whose `VEHICLE_NO` differs from the first entry's (`tracks::same_train`), and entries with no `CREATED_TIME`, `CAR_NO`, or usable `CAR_POSITION`.
5. The proxy SHALL emit carriages by Requirement 5 (sort, gaps filled, repeats rejected, colour and percentage per Requirement 4). A car whose `CUR_PERCENTAGE` is missing SHALL keep its colour status and use `-1`.
6. The proxy SHALL NOT set train-level `occupancy_status` or `occupancy_percentage` for this shape, and SHALL NOT compute them from the cars.
7. The reading's `CREATED_TIME` SHALL be the oldest among the accepted cars.
8. TODO(#15): once a real payload shows how a passenger count relates to a percentage, add the mapping and a requirement for it. Until then no mapping SHALL be guessed.

### Requirement 10: Consist fields in existing GTFS-Realtime slots

**User story:** As a feed consumer, I want official car numbers, car order, and the train number on the vehicle-position entity, in the fields GTFS-Realtime already has.

#### Acceptance criteria

1. WHEN a reading is applied and `VehicleDescriptor.id` is missing or blank, the proxy SHALL set it to `VEHICLE_NO`.
2. WHEN a reading is applied and `VehicleDescriptor.label` is missing or blank, the proxy SHALL set it to `VEHICLE_NO`.
3. The proxy SHALL NOT overwrite a non-empty upstream `id` or `label`, and SHALL NOT set `license_plate` or `wheelchair_accessible`.
4. WHEN the carriage list is present, each `CarriageDetails` SHALL use `CAR_NO` for `id` and `label` and `CAR_POSITION` for `carriage_sequence`, as in Requirement 5. The length of that list is the car count.
5. The proxy SHALL NOT write `SECTION_POSITION`, `CAR_REST`, or `VEHICLE_TYPE`, and SHALL NOT add a GTFS-Realtime extension for them.
