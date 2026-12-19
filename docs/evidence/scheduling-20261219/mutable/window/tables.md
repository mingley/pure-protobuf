
### Batch

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 7/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.31× alternate8 (upb) |
| clone_scan | 11/22 | 22/22 | 22/22 | 22/22 | 19/22 | 1.01× single4096 (upb-fast) |
| encode | 9/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.23× interleaved1024 (upb-fast) |
| parse | 9/22 | 20/22 | 19/22 | 21/22 | 12/22 | 0.43× alternate8 (upb-fast) |
| parse_edit | 6/18 | 14/18 | 13/18 | 15/18 | 9/18 | 0.28× unique1 (upb) |
| parse_scan | 11/22 | 18/22 | 18/22 | 22/22 | 10/22 | 0.48× alternate8 (upb-fast) |
| scan | 13/22 | 15/22 | 15/22 | 22/22 | 9/22 | 0.21× empty (upb-fast) |

### Mixed records

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 4/10 | 10/10 | 10/10 | 10/10 | 10/10 | 3.66× request_tiny (upb-fast) |
| clone_eq | 7/10 | 7/10 | 6/10 | 10/10 | 3/10 | 0.79× response_typical (upb-fast) |
| clone_read | 3/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.77× request_tiny (upb-fast) |
| clone_tree | 9/10 | 5/10 | 3/10 | 10/10 | 2/10 | 0.60× gm2_typical (upb-fast) |
| clone_view | 2/10 | 10/10 | 10/10 | 10/10 | 10/10 | 5.11× request_tiny (upb) |
| encode | 8/10 | 10/10 | 10/10 | 10/10 | 10/10 | 3.32× request_tiny (upb-fast) |
| encode_tree | 8/10 | 10/10 | 10/10 | 10/10 | 7/10 | 1.08× request_typical (upb) |
| forward | 6/10 | 10/10 | 10/10 | 10/10 | 8/10 | 1.11× request_tiny (upb) |
| parse | 5/10 | 10/10 | 10/10 | 10/10 | 4/10 | 1.05× request_tiny (upb) |
| parse_eq | 2/10 | 3/10 | 3/10 | 10/10 | 1/10 | 0.50× gm2_typical (upb-fast) |
| parse_read | 3/10 | 8/10 | 8/10 | 10/10 | 2/10 | 0.75× request_tiny (upb) |
| parse_tree | 2/10 | 0/10 | 0/10 | 1/10 | 0/10 | 0.28× gm2_typical (upb-fast) |
| parse_view | 4/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.87× request_tiny (upb) |
