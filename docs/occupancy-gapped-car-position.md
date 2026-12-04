# Gapped or duplicate `CAR_POSITION`

Tracks #26 (sub-issue of #24, itself a sub-issue of #15).

## What GTFS-Realtime requires

`CarriageDetails.carriage_sequence` starts at 1 for the first carriage in the direction of travel, then 2, 3, and so on. The proto says that if the second carriage in the direction of travel has value 3, consumers discard `multi_carriage_details` for the whole vehicle. A carriage with no data still needs a valid sequence number.

The proxy copies official `CAR_POSITION` into `carriage_sequence` only when the positions are exactly 1, 2, …, N. A gap or a duplicate drops the carriage list. Train-level occupancy is still written. Positions are not renumbered.

## Live official boards (3 Dec 2026, America/New_York)

These patterns were on official TrainData `getTrainSchedule19Rec` boards read at 5:01–5:02 PM. The fixture in this repo is a **synthetic reconstruction** of those position patterns, not the captured response (captured responses are not committed).

| Train | Cars and colours | Positions | Emitted carriages |
| --- | --- | --- | --- |
| 1625 (PASC) | 6514 yellow 63%; 6770 red 71%; train red 67% | 2, 3 | None. Train-level `STANDING_ROOM_ONLY` 67 is kept. |
| 1165 | five green cars | 2, 3, 4, 5, 6 | None. Train-level `EMPTY` 5 is kept. |
| 1122 | four cars, duplicate position 3 | 1, 2, 3, 3 | None. Train-level `MANY_SEATS_AVAILABLE` 26 is kept. |
| 66 | three green cars | 1, 2, 3 | Three carriages, sequences 1, 2, 3. |

## Decision

Three options were considered:

1. **Keep the drop. Do not renumber.** Official position numbers stay the sequence numbers when they are 1..N. Otherwise omit the list.
2. **Renumber the reported cars to 1..N** in `CAR_POSITION` order. Consumers would keep the list, but if position 1 is missing, the new sequence 1 is not the official leading car.
3. **Insert placeholder carriages** with no data for missing numbers, so reported cars keep their official positions and the list is contiguous. That invents carriages NJT did not send, and it does not repair a duplicate (1122).

**Chosen: option 1** (owner decision, 3 Dec 2026). It is the one that does not tell a consumer that a later car is the first carriage in the direction of travel, and it does not invent cars. Emitting the gapped numbers themselves would be discarded by consumers. The parser already behaves this way, so no code change is needed. Do not add renumbering or placeholder carriages without revisiting this decision.

Fixture: [`docs/fixtures/synthetic-gapped-and-duplicate-positions.json`](fixtures/synthetic-gapped-and-duplicate-positions.json).
