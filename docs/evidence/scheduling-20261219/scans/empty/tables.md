
### Batch

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 11/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.28× alternate8 (upb) |
| clone_scan | 12/22 | 21/22 | 21/22 | 22/22 | 19/22 | 1.00× single4096 (upb-fast) |
| encode | 13/22 | 22/22 | 22/22 | 22/22 | 21/22 | 1.29× interleaved1024 (upb-fast) |
| parse | 7/22 | 20/22 | 18/22 | 21/22 | 11/22 | 0.46× alternate8 (upb-fast) |
| parse_edit | 9/18 | 14/18 | 13/18 | 15/18 | 9/18 | 0.28× unique1 (upb-fast) |
| parse_scan | 14/22 | 19/22 | 17/22 | 22/22 | 10/22 | 0.50× alternate8 (upb-fast) |
| scan | 12/22 | 17/22 | 13/22 | 22/22 | 9/22 | 0.34× empty (upb-fast) |

### Mixed records

| Work | Before | C upb | C upb FASTTABLE | Google Rust upb | ≥1.5× all peers | Lowest pbrs speedup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| clone | 4/10 | 10/10 | 10/10 | 10/10 | 10/10 | 8.10× request_tiny (upb-fast) |
| clone_eq | 2/10 | 7/10 | 6/10 | 10/10 | 3/10 | 0.80× response_typical (upb-fast) |
| clone_read | 4/10 | 10/10 | 10/10 | 10/10 | 10/10 | 2.15× response_tiny (upb-fast) |
| clone_tree | 5/10 | 5/10 | 3/10 | 10/10 | 2/10 | 0.58× gm2_typical (upb-fast) |
| clone_view | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 8.18× request_tiny (upb) |
| encode | 5/10 | 10/10 | 10/10 | 10/10 | 10/10 | 3.35× request_tiny (upb) |
| encode_tree | 9/10 | 10/10 | 10/10 | 10/10 | 7/10 | 1.11× request_typical (upb) |
| forward | 6/10 | 10/10 | 10/10 | 10/10 | 8/10 | 1.09× request_tiny (upb) |
| parse | 3/10 | 10/10 | 10/10 | 10/10 | 4/10 | 1.19× request_tiny (upb) |
| parse_eq | 7/10 | 3/10 | 3/10 | 10/10 | 1/10 | 0.48× gm2_typical (upb-fast) |
| parse_read | 7/10 | 8/10 | 8/10 | 10/10 | 2/10 | 0.80× request_tiny (upb) |
| parse_tree | 5/10 | 0/10 | 0/10 | 1/10 | 0/10 | 0.27× gm2_typical (upb-fast) |
| parse_view | 6/10 | 10/10 | 10/10 | 10/10 | 10/10 | 2.01× request_tiny (upb) |
