
### Batch

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 16/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.29× alternate8 (upb) |
| clone_scan | 9/22 | 22/22 | 21/22 | 22/22 | 19/22 | 0.99× single4096 (upb-fast) |
| encode | 10/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.31× interleaved1024 (upb-fast) |
| parse | 10/22 | 21/22 | 19/22 | 21/22 | 11/22 | 0.48× alternate8 (upb-fast) |
| parse_edit | 16/18 | 14/18 | 13/18 | 15/18 | 9/18 | 0.33× unique1 (upb) |
| parse_scan | 9/22 | 18/22 | 16/22 | 22/22 | 10/22 | 0.51× alternate8 (upb-fast) |
| scan | 12/22 | 17/22 | 15/22 | 22/22 | 9/22 | 0.24× empty (upb-fast) |

### Mixed records

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 6/10 | 10/10 | 10/10 | 10/10 | 10/10 | 8.23× request_tiny (upb-fast) |
| clone_eq | 3/10 | 7/10 | 6/10 | 10/10 | 3/10 | 0.79× response_typical (upb-fast) |
| clone_read | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 2.17× response_tiny (upb-fast) |
| clone_tree | 4/10 | 5/10 | 3/10 | 10/10 | 2/10 | 0.58× gm2_typical (upb-fast) |
| clone_view | 4/10 | 10/10 | 10/10 | 10/10 | 10/10 | 7.28× request_tiny (upb-fast) |
| encode | 1/10 | 10/10 | 10/10 | 10/10 | 10/10 | 3.13× request_tiny (upb-fast) |
| encode_tree | 8/10 | 10/10 | 10/10 | 10/10 | 7/10 | 1.09× request_typical (upb) |
| forward | 4/10 | 10/10 | 10/10 | 10/10 | 8/10 | 1.14× request_tiny (upb) |
| parse | 6/10 | 10/10 | 10/10 | 10/10 | 4/10 | 1.20× request_tiny (upb) |
| parse_eq | 5/10 | 3/10 | 3/10 | 10/10 | 1/10 | 0.48× gm2_typical (upb-fast) |
| parse_read | 4/10 | 8/10 | 8/10 | 10/10 | 2/10 | 0.79× request_tiny (upb) |
| parse_tree | 7/10 | 0/10 | 0/10 | 1/10 | 0/10 | 0.27× gm2_typical (upb-fast) |
| parse_view | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.99× request_tiny (upb) |
