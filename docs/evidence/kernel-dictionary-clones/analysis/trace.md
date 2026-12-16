## Replay of the archived fixtures

| Case | Sample IDs | Buckets | First parse miss | Aliased slots | First clone miss | Parse requests | Clone requests |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| draw4 | 4 | 4 | none | 960 | none | 85 | 78 |
| draw16 | 16 | 16 | none | 960 | none | 85 | 78 |
| draw32 | 30 | 30 | 95 (ID 31) | 24 | 88 | 1,138 | 1,131 |
| labels16 | 16 | 16 | none | 960 | none | 85 | 78 |
| same1024 | 1 | 1 | none | 960 | none | 85 | 78 |
| pairs1024 | 32 | 30 | 64 (ID 32) | 0 | run | 1,165 | 520 |
| unique1024 | 64 | 56 | 64 (ID 64) | 0 | run | 1,165 | 1,032 |

The draw32 sample omits these IDs. Only the first miss is reached.

| ID | First slot | Bucket | Candidate ID | Sample slot |
| ---: | ---: | ---: | ---: | ---: |
| 31 | 95 | 254 | 29 | 36 |
| 10 | 149 | 229 | 23 | 53 |

## First parse failure across 64 synthetic seeds

| IDs | Sample | Unseen | Displaced | No miss | No aliases |
| ---: | --- | ---: | ---: | ---: | ---: |
| 8 | random | 0 | 0 | 64 | 0 |
| 8 | covered | 0 | 0 | 64 | 0 |
| 16 | random | 19 | 0 | 45 | 6 |
| 16 | covered | 0 | 0 | 64 | 0 |
| 32 | random | 45 | 19 | 0 | 49 |
| 32 | covered | 0 | 64 | 0 | 34 |
| 64 | random | 55 | 9 | 0 | 64 |
| 64 | covered | 0 | 64 | 0 | 48 |

## Placement and identity controls on draw16

| Change | Clone 1 requests | Clone 2 requests |
| --- | ---: | ---: |
| Wire slot 64 | 1,032 | 1,032 |
| Wire slot 71 | 1,032 | 1,032 |
| Wire slot 72 | 1,149 | 1,149 |
| Replace slot 64 | 1,032 | 1,032 |
| Replace slot 68 | 1,158 | 1,032 |
| Colliding header blocks | 1,158 | 1,032 |
