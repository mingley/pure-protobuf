
### Batch

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 11/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.29× alternate8 (upb) |
| clone_scan | 13/22 | 22/22 | 22/22 | 22/22 | 19/22 | 1.00× single4096 (upb) |
| encode | 14/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.31× interleaved1024 (upb-fast) |
| parse | 10/22 | 21/22 | 18/22 | 21/22 | 11/22 | 0.47× alternate8 (upb-fast) |
| parse_edit | 17/18 | 14/18 | 13/18 | 15/18 | 9/18 | 0.32× unique1 (upb-fast) |
| parse_scan | 14/22 | 18/22 | 16/22 | 22/22 | 10/22 | 0.51× alternate8 (upb-fast) |
| scan | 12/22 | 16/22 | 15/22 | 22/22 | 9/22 | 0.24× empty (upb-fast) |

### Mixed records

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 8.26× request_tiny (upb-fast) |
| clone_eq | 4/10 | 8/10 | 6/10 | 10/10 | 3/10 | 0.80× response_tiny (upb-fast) |
| clone_read | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 2.18× response_tiny (upb-fast) |
| clone_tree | 8/10 | 6/10 | 3/10 | 10/10 | 2/10 | 0.58× gm2_typical (upb-fast) |
| clone_view | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 8.11× response_tiny (upb-fast) |
| encode | 6/10 | 10/10 | 10/10 | 10/10 | 10/10 | 3.39× request_tiny (upb) |
| encode_tree | 1/10 | 10/10 | 10/10 | 10/10 | 7/10 | 1.08× request_typical (upb) |
| forward | 7/10 | 10/10 | 10/10 | 10/10 | 8/10 | 1.14× request_tiny (upb) |
| parse | 7/10 | 10/10 | 10/10 | 10/10 | 4/10 | 1.19× request_tiny (upb) |
| parse_eq | 4/10 | 3/10 | 3/10 | 10/10 | 1/10 | 0.48× gm2_typical (upb-fast) |
| parse_read | 6/10 | 8/10 | 8/10 | 10/10 | 2/10 | 0.80× request_tiny (upb) |
| parse_tree | 3/10 | 0/10 | 0/10 | 1/10 | 0/10 | 0.26× gm2_typical (upb-fast) |
| parse_view | 4/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.97× request_tiny (upb) |
