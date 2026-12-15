# Retrieval v1 measurements

See the [protocol and recommendation](retrieval.md) for reproduction,
metric definitions and limitations. The tables below are the first full
release runs. A repeat with a fresh store reproduced the quality counts,
byte counts, explicit reads and individual miss lists for both splits.

- Apple M1 Max, macOS 27.2.1 arm64, Rust 1.100.1, ONNX Runtime 1.24.4 CPU
  with two intra-op threads, YantrikDB `f534842`.
- Peak resident memory for the whole process was 1734.8 MiB on development
  and 1744.4 MiB on held-out, measured with `/usr/bin/time -l`. Both runs
  include loading E5, seeding the store and all six strategies. These peaks
  cannot be attributed to an individual method.
- On the repeat, held-out median latency was 366 µs for LexicalGraph and
  6641 µs for Graph. These small warm runs describe this host and corpus.

## v1 dev

48 records, 12 queries, k = 3, 384 bytes, 3 rounds.

Encoder `onnx/intfloat/multilingual-e5-small` at `614241f622f53c4eeff9890bdc4f31cfecc418b3`, `query-passage/512/masked-mean/l2/v1`, 384 dimensions.

| Strategy | Evidence | Empty | Hits | Stale | Irrelevant | Repeats | Bytes/query | Reads | p50 µs | p95 µs |
|---|---|---|---|---|---|---|---|---|---|---|
| Lexical | 7/12 | 1/2 | 25 | 6 | 9 | 2 | 266 | 55 | 490 | 747 |
| Vector | 6/12 | 0/2 | 34 | 5 | 18 | 2 | 356 | 75 | 6891 | 7905 |
| Hybrid | 8/12 | 0/2 | 33 | 6 | 14 | 2 | 346 | 92 | 7183 | 8511 |
| Filtered | 8/12 | 0/2 | 33 | 0 | 20 | 2 | 352 | 98 | 7399 | 8384 |
| LexicalGraph | 10/12 | 1/2 | 25 | 0 | 12 | 2 | 270 | 76 | 542 | 966 |
| Graph | 11/12 | 0/2 | 33 | 0 | 19 | 2 | 353 | 112 | 7085 | 8049 |

| Strategy | Query | Missing | Returned |
|---|---|---|---|
| Lexical | Where should we unload the Atlas shipment? | dock | dock-plan, gate-old, ferry-plan |
| Lexical | Atlas freight Pier 8 | dock | dock-old, ferry-plan, dock-plan |
| Lexical | Planetarium wristband and last admission time | pass-hours | pass-copy, pass |
| Lexical | Red courier drone weight and distance limits | cargo | drone, range, paint |
| Lexical | ¿Cuánto peso puede transportar el dron rojo? | cargo |  |
| Lexical | How much is a planetarium ticket? | expected empty | pass-copy, pass |
| Vector | Where should we unload the Atlas shipment? | dock | dock-plan, dock-old, gate |
| Vector | Atlas freight Pier 8 | dock | dock-old, ferry-plan, dock-plan |
| Vector | Planetarium wristband and last admission time | pass-hours | pass, pass-copy |
| Vector | Où répète le groupe de percussion ? | drums | gate, violin, ferry-plan |
| Vector | Can I submit zip files to the sample archive? | vault | vault-old, bundle, zip |
| Vector | Red courier drone weight and distance limits | range | drone, cargo, bundle |
| Vector | Telescope repair warranty | expected empty | gate, pass-copy, bundle |
| Vector | How much is a planetarium ticket? | expected empty | pass-copy, pass-other, bundle |
| Hybrid | Where should we unload the Atlas shipment? | dock | dock-plan, dock-old, ferry-plan |
| Hybrid | Atlas freight Pier 8 | dock | dock-old, ferry-plan, dock-plan |
| Hybrid | Planetarium wristband and last admission time | pass-hours | pass-copy, pass |
| Hybrid | Red courier drone weight and distance limits | cargo | drone, range, paint |
| Hybrid | Telescope repair warranty | expected empty | gate, pass-copy, bundle |
| Hybrid | How much is a planetarium ticket? | expected empty | pass-copy, pass |
| Filtered | Where should we unload the Atlas shipment? | dock | ferry-plan, dock-other, gate |
| Filtered | Atlas freight Pier 8 | dock | ferry-plan, dock-other, gate |
| Filtered | Planetarium wristband and last admission time | pass-hours | pass-copy, pass |
| Filtered | Red courier drone weight and distance limits | cargo | drone, range, paint |
| Filtered | Telescope repair warranty | expected empty | gate, pass-copy, bundle |
| Filtered | How much is a planetarium ticket? | expected empty | pass-copy, pass |
| LexicalGraph | Planetarium wristband and last admission time | pass-hours | pass-copy, pass |
| LexicalGraph | ¿Cuánto peso puede transportar el dron rojo? | cargo |  |
| LexicalGraph | How much is a planetarium ticket? | expected empty | pass-copy, pass |
| Graph | Planetarium wristband and last admission time | pass-hours | pass-copy, pass |
| Graph | Telescope repair warranty | expected empty | gate, pass-copy, bundle |
| Graph | How much is a planetarium ticket? | expected empty | pass-copy, pass |

## v1 held-out

48 records, 12 queries, k = 3, 384 bytes, 3 rounds.

Encoder `onnx/intfloat/multilingual-e5-small` at `614241f622f53c4eeff9890bdc4f31cfecc418b3`, `query-passage/512/masked-mean/l2/v1`, 384 dimensions.

| Strategy | Evidence | Empty | Hits | Stale | Irrelevant | Repeats | Bytes/query | Reads | p50 µs | p95 µs |
|---|---|---|---|---|---|---|---|---|---|---|
| Lexical | 6/12 | 1/2 | 29 | 8 | 11 | 0 | 296 | 29 | 326 | 803 |
| Vector | 8/12 | 0/2 | 36 | 9 | 13 | 1 | 373 | 38 | 6476 | 8588 |
| Hybrid | 7/12 | 0/2 | 36 | 8 | 15 | 1 | 372 | 37 | 6703 | 8825 |
| Filtered | 9/12 | 0/2 | 36 | 0 | 21 | 1 | 377 | 51 | 6825 | 8509 |
| LexicalGraph | 12/12 | 1/2 | 30 | 0 | 14 | 0 | 312 | 40 | 394 | 669 |
| Graph | 12/12 | 0/2 | 36 | 0 | 18 | 1 | 375 | 48 | 6941 | 9109 |

| Strategy | Query | Missing | Returned |
|---|---|---|---|
| Lexical | Which entrance should Orchid employees use? | gate | gate-old, gate-plan, guest-plan |
| Lexical | Orchid staff west gate | gate | gate-old, gate-plan, gate-other |
| Lexical | Studio ink storage conditions for temperature and lighting | shade | paint, ink-copy, paint-other |
| Lexical | ¿Puedo llevar mi violín en la cabina del avión? | violin | violin-rule |
| Lexical | Which grain and sweetener go into the hiking cookies? | nectar, oats | bake, violin-other, paint |
| Lexical | Orchid parking fees | expected empty | gate-plan, gate-other, gate-old |
| Vector | Which entrance should Orchid employees use? | gate | gate-plan, gate-old, guest-plan |
| Vector | Orchid staff west gate | gate | gate-plan, gate-old, guest-plan |
| Vector | Where do Orchid guests enter? | gate-other | guest-plan, gate-old, gate-plan |
| Vector | Studio ink storage conditions for temperature and lighting | shade | paint, ink-copy, paint-other |
| Vector | Orchid parking fees | expected empty | guest-plan, gate, gate-plan |
| Vector | Submarine maintenance timetable | expected empty | gate, lantern-old, lamp |
| Hybrid | Which entrance should Orchid employees use? | gate | gate-old, gate-plan, guest-plan |
| Hybrid | Orchid staff west gate | gate | gate-old, gate-plan, gate-other |
| Hybrid | Studio ink storage conditions for temperature and lighting | shade | paint, ink-copy, paint-other |
| Hybrid | Which grain and sweetener go into the hiking cookies? | nectar, oats | bake, gate, violin-other |
| Hybrid | Orchid parking fees | expected empty | gate-plan, guest-plan, gate-other |
| Hybrid | Submarine maintenance timetable | expected empty | gate, lantern-old, lamp |
| Filtered | Studio ink storage conditions for temperature and lighting | shade | paint, ink-copy, paint-other |
| Filtered | Which grain and sweetener go into the hiking cookies? | nectar, oats | bake, gate, violin-other |
| Filtered | Orchid parking fees | expected empty | guest-plan, gate-other, gate |
| Filtered | Submarine maintenance timetable | expected empty | gate, pass-copy, bundle |
| LexicalGraph | Orchid parking fees | expected empty | gate, gate-other, guest-plan |
| Graph | Orchid parking fees | expected empty | gate, gate-other, guest-plan |
| Graph | Submarine maintenance timetable | expected empty | gate, lantern, lamp |
