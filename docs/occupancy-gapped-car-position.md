# Gapped or duplicate `CAR_POSITION`

Tracks #28 and #26 (#26 is a sub-issue of #24, itself a sub-issue of #15).

## What GTFS-Realtime requires

`CarriageDetails.carriage_sequence` starts at 1 for the first carriage in the direction of travel, then 2, 3, and so on. The proto says that if the second carriage in the direction of travel has value 3, consumers discard `multi_carriage_details` for the whole vehicle. A carriage with no data still needs a valid sequence number.

The proxy copies official `CAR_POSITION` into `carriage_sequence`. A missing position is filled with a carriage that has no data. A duplicate drops the carriage list. Train-level occupancy is still written. Positions are not renumbered.

## Live official boards (3 Dec 2026, America/New_York)

These patterns were on official TrainData `getTrainSchedule19Rec` boards read at 5:01–5:02 PM. The fixture in this repo is a **synthetic reconstruction** of those position patterns, not the captured response (captured responses are not committed).

| Train | Cars and colours | Positions | Emitted carriages |
| --- | --- | --- | --- |
| 1625 (PASC) | 6514 yellow 63%; 6770 red 71%; train red 67% | 2, 3 | Three carriages: 1 has no data, then 6514 and 6770. |
| 1165 | five green cars | 2, 3, 4, 5, 6 | Six carriages: 1 has no data, then the five cars. |
| 1122 | four cars, duplicate position 3 | 1, 2, 3, 3 | None. Train-level `MANY_SEATS_AVAILABLE` 26 is kept. |
| 66 | three green cars | 1, 2, 3 | Three carriages, sequences 1, 2, 3. |

## Decision

Three options were considered:

1. **Keep the drop. Do not renumber.** Official position numbers stay the sequence numbers when they are 1..N. Otherwise omit the list.
2. **Renumber the reported cars to 1..N** in `CAR_POSITION` order. Consumers would keep the list, but if position 1 is missing, the new sequence 1 is not the official leading car.
3. **Insert placeholder carriages** with no data for missing numbers, so reported cars keep their official positions and the list is contiguous. That invents carriages NJT did not send, and it does not repair a duplicate (1122).

**Chosen: option 3 for gaps; duplicates still drop** (owner decision, 29 Dec 2026, #28). This reverses the 3 Dec 2026 choice of option 1.

- Gaps are common, so option 1 lost most consists. In one check of the served feed on 29 Dec 2026, 12 trains had a TrainData reading and one had a carriage list. The raw boards were not read, so some of the other 11 may have had no cars at all rather than a gap.
- The proto allows a carriage with no data to hold a valid sequence number. A filled position has `NO_DATA_AVAILABLE`, `-1`, and no `id` or `label`, so it cannot be read as a car NJ Transit named.
- Reported cars keep their official position, so no later car is presented as the first one.
- A duplicate (1122) does not say which car is where. Keeping one of the two would hide a real car, so the list is still omitted.
- A position above 32 is ignored, so a bad value cannot create a long list.

Limit: cars missing behind the last reported one cannot be detected. The carriage count is a minimum train length.

Fixture: [`docs/fixtures/synthetic-gapped-and-duplicate-positions.json`](fixtures/synthetic-gapped-and-duplicate-positions.json).
