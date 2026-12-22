# Page cost model

Changes are relative to a single edit of the same input. All byte counts use requested sizes. Peak covers both clone generations.

| Case | Edits | Pages | Modeled extra input calls | Predicted extra live bytes | Observed extra live bytes | Parse + edit calls | First clone calls | Peak bytes |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| unique1024 | two | 0 | 1 | 0 | 0 | 5 | 2 | 11,056 |
| unique1024 | three | 1 | 2 | 1,192 | 1,192 | 9 | 2 | 12,248 |
| labels16 | two | 0 | 0 | 0 | 0 | 3 | 2 | 11,056 |
| labels16 | three | 1 | 0 | 1,192 | 1,192 | 6 | 2 | 12,248 |
| varied1024 | two | 0 | 1 | 0 | 0 | 15 | 2 | 19,937 |
| varied1024 | three | 1 | 2 | 1,192 | 1,192 | 19 | 2 | 21,129 |
| unique1024 | half | 32 | 511 | 21,032 | 21,032 | 549 | 2 | 32,088 |
| unique1024 | all | 32 | 1,023 | 21,032 | 21,032 | 1,061 | 2 | 32,088 |
| pairs1024 | half | 32 | 511 | 21,032 | 21,032 | 549 | 2 | 32,088 |
| pairs1024 | all | 32 | 1,023 | 21,032 | 21,032 | 1,061 | 2 | 32,088 |
| same1024 | half | 32 | 511 | 21,032 | 21,032 | 549 | 2 | 32,088 |
| same1024 | all | 32 | 1,023 | 21,032 | 21,032 | 1,061 | 2 | 32,088 |
| cyclic1024 | half | 32 | 511 | 21,032 | 21,032 | 549 | 2 | 32,088 |
| cyclic1024 | all | 32 | 1,023 | 21,032 | 21,032 | 1,061 | 2 | 32,088 |
| draw32 | half | 32 | 511 | 21,032 | 21,032 | 549 | 2 | 32,088 |
| draw32 | all | 32 | 1,023 | 21,032 | 21,032 | 1,061 | 2 | 32,088 |
| split1024 | half | 32 | 511 | 21,032 | 21,032 | 559 | 2 | 39,312 |
| split1024 | all | 32 | 895 | 21,032 | 21,032 | 943 | 2 | 39,312 |
| empty1024 | half | 32 | 0 | 21,032 | 21,032 | 37 | 2 | 23,896 |
| empty1024 | all | 32 | 0 | 21,032 | 21,032 | 37 | 2 | 23,896 |
| labels16 | half | 32 | 0 | 21,032 | 21,032 | 37 | 2 | 32,088 |
| labels16 | all | 32 | 0 | 21,032 | 21,032 | 37 | 2 | 32,088 |
