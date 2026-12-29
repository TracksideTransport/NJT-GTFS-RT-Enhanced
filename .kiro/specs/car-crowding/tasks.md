# Tasks

Implementation of `.kiro/specs/car-crowding/`. Issue #12 is not in this list.

- [x] 1. Configuration
  - Add `NJT_OCCUPANCY`, `NJT_OCCUPANCY_STATIONS`, `NJT_OCCUPANCY_POLL_SECS`, and `NJT_OCCUPANCY_MAX_AGE_SECS` to `Config`, defaulting to on, `SE,NP,MP,TR`, 180, and 1200.
  - Reject unknown stations, an empty station list, and out-of-range intervals at startup.
  - Build the TrainData client when track boards or crowding is on, using the existing token store.
  - _Requirements: 1.1, 1.2, 1.3, 1.4, 2.1, 2.2, 2.3, 2.4, 2.5, 6.7_

- [x] 2. Colour map and CAPACITY parser
  - Map trimmed colours with the unverified thresholds. Ignore `PREV_*` and section percentages.
  - Parse one train reading and its cars. Sort cars. Fill missing positions with no-data cars and drop a list with a repeated position (issue #28; originally any gap dropped the list).
  - Treat `CREATED_TIME` as America/New_York.
  - _Requirements: 4.1–4.10, 5.1–5.7, 6.5, 6.6, 6.8_

- [x] 3. Vehicle-position merge
  - Join with `tracks::same_train` on entity id, vehicle id, vehicle label, and an indexed trip’s train number.
  - Do not create entities. Do not overwrite a vehicle whose upstream feed already has a percentage or cars; replace an upstream status that comes alone.
  - Re-encode only when a field changes.
  - _Requirements: 6.1, 6.2, 6.3, 6.4, 7.1_

- [x] 4. Poll loop and shared board fetch
  - Cache readings per station. Replace a station snapshot only after a successful fetch.
  - Call only `fetch_station_board`. Stagger the cycle.
  - When track boards are also on, feed each shared body to `TrackHub` and do not start the track poller. Leave the track poller as it is when crowding is off.
  - _Requirements: 2.6–2.10, 3.1–3.4, 6.9_

- [x] 5. HTTP, health, and README
  - Apply the merge after the realtime cache. Set `x-njt-occupancy` to `added` or `passthrough` on rail vehicle positions only.
  - Extend `/healthz` with occupancy on/off, last success, and fresh train count.
  - Document the feature, the assumptions, the stations, and the environment variables in the README. Add `occupancy` to the crate module map.
  - _Requirements: 1.5, 7.1–7.5_

- [x] 6. Fixtures and tests
  - Add the synthetic yellow/red/grey fixture and the unit tests listed in Requirement 8.
  - Prove the poller does not call any client method except `fetch_station_board`, and that a shared station is fetched once.
  - Run fmt, clippy, test, and rustdoc from a clean tree.
  - _Requirements: 3.4, 8.1–8.4_

- [x] 7. Issue #15: both `CAPACITY` shapes (draft, unconfirmed)
  - Tests for the sectioned shape and tolerant parsing of the reported one-entry-per-car shape through known keys only (Requirement 9).
  - README and spec list each unverified assumption with its status.
- [ ] 8. TODO(#15): map `CUR_PASSENGER_COUNT` to `occupancy_percentage` after a real payload is seen. Blocked on evidence; nothing is guessed.
- [x] 9. Default `NJT_OCCUPANCY` on (issue #15, owner request to ship in the GTFS now). `off` / `false` / `0` still disables it. Fill empty `vehicle.id` and `vehicle.label` with `VEHICLE_NO`. Document fields with no GTFS-Realtime slot.
