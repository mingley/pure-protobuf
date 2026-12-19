
### Batch

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 0/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.29× alternate8 (upb) |
| clone_scan | 9/22 | 21/22 | 21/22 | 22/22 | 18/22 | 0.99× single4096 (upb-fast) |
| encode | 8/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.22× interleaved1024 (upb-fast) |
| parse | 12/22 | 20/22 | 18/22 | 21/22 | 12/22 | 0.45× alternate8 (upb-fast) |
| parse_edit | 5/18 | 14/18 | 13/18 | 15/18 | 9/18 | 0.26× unique1 (upb-fast) |
| parse_scan | 13/22 | 17/22 | 17/22 | 22/22 | 10/22 | 0.48× alternate8 (upb-fast) |
| scan | 15/22 | 15/22 | 15/22 | 22/22 | 9/22 | 0.21× empty (upb-fast) |

### Mixed records

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 0/10 | 10/10 | 10/10 | 10/10 | 10/10 | 4.51× request_tiny (upb-fast) |
| clone_eq | 5/10 | 7/10 | 6/10 | 10/10 | 3/10 | 0.80× response_typical (upb-fast) |
| clone_read | 0/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.85× request_tiny (upb-fast) |
| clone_tree | 5/10 | 5/10 | 3/10 | 10/10 | 2/10 | 0.57× gm2_typical (upb-fast) |
| clone_view | 0/10 | 10/10 | 10/10 | 10/10 | 10/10 | 5.32× request_tiny (upb) |
| encode | 7/10 | 10/10 | 10/10 | 10/10 | 10/10 | 3.29× request_tiny (upb-fast) |
| encode_tree | 10/10 | 10/10 | 10/10 | 10/10 | 7/10 | 1.09× request_typical (upb) |
| forward | 1/10 | 10/10 | 10/10 | 10/10 | 8/10 | 1.11× request_tiny (upb) |
| parse | 2/10 | 10/10 | 10/10 | 10/10 | 3/10 | 1.07× request_tiny (upb) |
| parse_eq | 2/10 | 3/10 | 3/10 | 10/10 | 1/10 | 0.50× gm2_typical (upb-fast) |
| parse_read | 1/10 | 8/10 | 8/10 | 10/10 | 1/10 | 0.74× request_tiny (upb) |
| parse_tree | 3/10 | 0/10 | 0/10 | 0/10 | 0/10 | 0.27× gm2_typical (upb-fast) |
| parse_view | 2/10 | 10/10 | 10/10 | 10/10 | 10/10 | 1.86× request_tiny (upb) |
