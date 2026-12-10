# Occupancy live-validation plan (issue #15)

Draft plan only. Do not start this run, deploy the proxy beyond localhost, or spend NJ Transit tokens until the owner approves the validation week. Transit work is on hold until the third week of December 2026 for that run.

**Update (3 Dec 2026):** the owner asked to ship occupancy and consist in the GTFS now, ahead of this 7-day validation. PR #20 turns `NJT_OCCUPANCY` on by default (`off` still disables it) and fills empty `vehicle.id` / `vehicle.label` with `VEHICLE_NO`. This draft stays unmerged. The checks below remain open on issue #15; they are how we verify the feature after it ships, not a gate on the default itself.

## Purpose

Car crowding is already in the proxy (issues #11, PRs #13 and #14), with tests for both `CAPACITY` shapes (#16) and live-evidence docs (#18). What remains is a short localhost run that records coverage, join accuracy, call volume, and the still-open assumptions, then a written default-on/off recommendation for the owner to approve.

## What is already known (3 Dec 2026)

Do not spend tokens re-proving these points. Use the run to extend them.

- **Live shape.** Official TrainData boards used `CAPACITY[0].SECTIONS[].CARS[]` (train 3852: eight cars, `CAR_POSITION` 1 to 8 with no gaps, a colour and a percentage per car). The one-entry-per-car form was not seen and is parser fallback only.
- **Colours.** Yellow has been seen (train 3852). Red has not. The earlier "only green seen" note is stale.
- **Car order.** On train 3852, positions 1 to 3 were the Front group, 4 to 6 Middle, and 7 and 8 Back, so position 1 sits at the front end by group. Order within a group is unconfirmed.
- **Join.** Trackside matched readings to live trains by train number. This proxy's own join against its `/rail/vehicle-positions.pb` has not been checked.
- **Train 3251.** A train-level reading with no cars; cause not determined.

## Quota math (no live calls)

All figures are America/New_York days, matching NJ Transit's token reset at midnight Eastern.

| Call | Cadence at the defaults | Per Eastern day | Documented limit |
| --- | --- | --- | --- |
| TrainData `getTrainSchedule19Rec` | 4 stations (`SE`, `NP`, `MP`, `TR`) every 180 seconds, staggered by 45 seconds inside the cycle | `4 * 86,400 / 180 = 1,920` | About 40,000 current-data / vehicle calls per day on the TrainData API |
| TrainData `getToken` | Mint lazily, reuse until the next Eastern midnight, persist in `NJT_TOKEN_CACHE`. Never call `isValidToken` | **1** if the cache starts cold or rolls at midnight; 0 extra if a still-valid cached token exists | 10 per Eastern day, shared with `isValidToken`. The proxy caps itself at 10 and does not call `isValidToken` |
| Rail `getToken` | Same cache and midnight rule, separate budget from TrainData | **1** to serve rail GTFS-RT (including `getVehiclePositions`) if the rail token is not already cached | 10 per Eastern day on the rail API |
| Rail `getVehiclePositions` | Only when a client hits `/rail/vehicle-positions.pb` and the `NJT_RT_TTL_SECS` cache (default 20) is stale | **480** if an observer polls the local proxy every 180 seconds (`86,400 / 180`) | No separate published cap is recorded in this repo. Do not lower the TTL or poll faster than the occupancy cycle |

1,920 board calls is about 4.8% of the 40,000 current-data budget, leaving plenty of headroom. The 10-call token budgets are the tight constraint: the run must cache tokens and must not restart the process in a way that remints them.

If track boards are also on at their defaults, the four crowding stations stay on the 180-second cadence and the other six track stations add `6 * 86,400 / 600 = 864` calls, about 2,784 TrainData board calls per day (about 7% of 40,000), plus the same one TrainData `getToken`. The planned run keeps `NJT_TRACK_BOARDS=off` so the occupancy load is measured on its own.

## How to run it (after approval)

Host: the owner's box, bound to `127.0.0.1` only. No public deploy, no extra environments, no official or unofficial hosts other than the documented TrainData and rail GTFS-RT APIs.

```bash
export NJT_RAIL_USERNAME='your-username'
export NJT_RAIL_PASSWORD='your-password'
export NJT_TOKEN_CACHE="$HOME/.config/njt-gtfs-proxy/tokens.json"
export NJT_PROXY_BIND=127.0.0.1:8080
export NJT_OCCUPANCY=on
# NJT_OCCUPANCY_STATIONS and NJT_OCCUPANCY_POLL_SECS stay at SE,NP,MP,TR and 180
# Leave NJT_TRACK_BOARDS unset (off)
cargo run --release --locked -p njt-gtfs-proxy
```

Leave it running for seven America/New_York days, including a weekend. If the process must be restarted, keep `NJT_TOKEN_CACHE` pointed at the same file so a restart does not spend another `getToken`.

`/healthz` already reports whether the poller is on, `occupancy_last_success`, and `occupancy_trains`. That is not enough for the checks below. When the run is approved, a small follow-up (not this document) can add **summary-only** counters: no raw board JSON, no tokens, no feed bytes, and nothing from that log is committed. Suggested counters, written to a local file outside the repo:

- Per station, per cycle: number of board `ITEMS`, how many had a non-empty `CAPACITY`, transport or parse failures.
- Shape seen: sectioned `SECTIONS[].CARS[]`, flat one-entry-per-car, or neither.
- Colour histogram at train and car level (green, yellow, red, other).
- `(colour, percentage)` pairs, with extra detail when the percentage is at most 10 or at least 120.
- Train-level reading with no carriages (the 3251 case): train number, station, time, and whether cars appear on a later cycle.
- For each sectioned reading: section label (`Front` / `Middle` / `Back`) with the `CAR_POSITION` values in that section. Car numbers may be recorded as a consist summary; do not store the rest of the board.
- Board-fetch and `getToken` counts for the Eastern day, to compare with the 1,920 + 1 estimate.

A localhost observer can `GET /healthz` and `GET /rail/vehicle-positions.pb` every 180 seconds (the occupancy cycle, not the 20-second realtime TTL) and record the `x-njt-occupancy` header plus join results. That observer must not call NJ Transit itself.

Rules for the run:

- Official TrainData and rail GTFS-RT only. No scraping, no private app hosts, no automated DepartureVision or website calls.
- Do not print, log, or commit credentials, tokens, captured boards, or feed bytes.
- Do not raise `TokenPolicy::daily_cap` above 10 and do not call `isValidToken`.
- Do not change `NJT_OCCUPANCY`'s default in the same work as the run.

## Checks

### 1. Seven-day `CAPACITY` coverage

For each of `SE`, `NP`, `MP`, and `TR`, record how often a board item has a non-empty `CAPACITY`, by hour of day and by weekday versus weekend. Coverage is expected to be low at origin-like times and higher mid-route; this run is how we find out. Write the totals into the README or `.kiro/specs/car-crowding/` after the week, as issue #15 requires. No raw payloads.

### 2. Join accuracy against this proxy's vehicle-positions feed

On each observer cycle, compare fresh occupancy readings with entities in the local `/rail/vehicle-positions.pb`. Count:

- readings that match an entity (via entity id, `vehicle.id`, `vehicle.label`, or a static trip's train number);
- readings with no matching entity;
- entities that already had occupancy and were left unchanged;
- header `x-njt-occupancy` as `added` versus `passthrough`.

List mismatch cases by train number and a short reason (not seen in the feed, ambiguous id, stale reading, and so on). This is the check PR #14 could not do, because the live vehicle-positions feed was not part of the original exploration.

### 3. Daily call counts versus documented limits

From the summary counters, compare measured TrainData board fetches and `getToken` calls with the table above. A healthy day is about 1,920 board calls and one TrainData token, well under 40,000 and 10. Investigate days that are far above the estimate (unexpected remints, tight restarts) or far below it (poller stopped). Record rail `getVehiclePositions` refreshes from the observer as well (about 480 per day at a 180-second poll).

### 4. Train 3251, and other train-level readings with no cars

Whenever a sectioned object has a train-level colour or percentage and no usable carriage list, record the train number, station, time, and whether the list is empty, non-contiguous, or dropped for another parser reason. Watch whether cars appear on a later cycle for the same train. One example is already on record (train 3251, 3 Dec 2026); the run should show whether that is rare, typical for some trains, or a passing glitch.

### 5. Order within a section

From official TrainData only, record section label versus `CAR_POSITION` for sectioned readings. The open question is not whether position 1 sits in the Front group (that is already supported) but whether positions inside a group run front-to-back in consist order. Array order in `CARS[]` is not enough to prove physical order.

Do not scrape NJ Transit's DepartureVision page to answer this. A one-off manual look in a browser, as reference evidence only, is an owner decision (see below). If that is not approved, leave within-section order marked unconfirmed.

### 6. The 5% and 130% colour cut-offs

Collect live `(colour, percentage)` pairs at train and car level. The mapping under test is: green at or below 5 is `EMPTY`; any other green is `MANY_SEATS_AVAILABLE`; yellow is `FEW_SEATS_AVAILABLE` regardless of percentage; red below 130 is `STANDING_ROOM_ONLY`; red at or above 130 is `CRUSHED_STANDING_ROOM_ONLY`.

NJ Transit does not publish these cuts, so the run cannot "confirm official documentation." It can only show whether live pairs are consistent with the constants, especially greens near 5 and reds near 130. If red never appears, or if no green at or below 5 is seen, leave those cuts marked unknown and keep the named constants as they are.

## Default recommendation (for the owner to approve)

Superseded for the default itself: the owner asked to ship occupancy in the GTFS now, and PR #20 changes the default to on. `NJT_OCCUPANCY=off` remains the opt-out. Quota was never the blocker (1,920 board calls and one TrainData token per Eastern day vs 40,000 and 10). The 5% / 130% cuts, within-section order, the no-cars case, and this proxy's own join are still unverified and should be recorded after the localhost week, without changing the default again unless the results say it should go back to off.

## Out of scope

- Filing a `CAPACITY` issue on `njt-mcp` (wait until this validation is done).
- Content advisories, `getTrainMap`, and `GetClosestStation`.
- Changing thresholds, poll intervals, station lists, or token caps as part of the run.
- Publishing, tagging, or merging anything on an agent's initiative.

## Owner decisions

1. Approve a seven-day localhost run on the box, no earlier than the third week of December 2026?
2. After the results note exists, keep the new default `on`, or revert to `off`?
3. Optional: allow one manual, non-automated look at NJ Transit's DepartureVision page as reference evidence for within-section order?
